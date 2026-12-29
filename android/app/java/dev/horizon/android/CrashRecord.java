package dev.horizon.android;

import android.app.ActivityManager;
import android.app.ApplicationExitInfo;
import android.content.Context;
import android.os.Build;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Date;

/**
 * What Android recorded when the game's process last ended. A crash in native code ends it before
 * the game can log anything; Android 12 and newer keep its signal and backtrace, as a protobuf
 * (system/core/debuggerd/proto/tombstone.proto) of which this reads the few fields a report needs.
 */
final class CrashRecord {
    private static final int RECORDS = 3;

    private CrashRecord() {}

    static String read(Context context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return "";
        }
        StringBuilder text = new StringBuilder();
        int found = 0;
        for (ApplicationExitInfo exit : context.getSystemService(ActivityManager.class)
                .getHistoricalProcessExitReasons(null, 0, 0)) {
            if (!exit.getProcessName().endsWith(":game") || found++ >= RECORDS) {
                continue;
            }
            text.append("\n--- game ended ").append(new Date(exit.getTimestamp()))
                    .append(": reason ").append(exit.getReason())
                    .append(", status ").append(exit.getStatus())
                    .append(", memory ").append(exit.getRss() >> 10).append(" MB, ")
                    .append(exit.getDescription()).append('\n');
            if (exit.getReason() == ApplicationExitInfo.REASON_CRASH_NATIVE) {
                try (InputStream trace = exit.getTraceInputStream()) {
                    if (trace != null) {
                        tombstone(text, bytes(trace));
                    }
                } catch (IOException | RuntimeException e) {
                    text.append("(the backtrace can't be read: ").append(e).append(")\n");
                }
            }
        }
        return text.toString();
    }

    private static byte[] bytes(InputStream in) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buffer = new byte[1 << 16];
        for (int n; (n = in.read(buffer)) > 0; ) {
            out.write(buffer, 0, n);
        }
        return out.toByteArray();
    }

    private static void tombstone(StringBuilder text, byte[] data) {
        long crashed = 0;
        for (Field f = new Field(data); f.next(); ) {
            if (f.number == 6) {
                crashed = f.value;
            } else if (f.number == 10) {
                text.append("signal");
                for (Field s = new Field(f.bytes); s.next(); ) {
                    if (s.number == 2 || s.number == 4) {
                        text.append(' ').append(s.text());
                    } else if (s.number == 9) {
                        text.append(" at 0x").append(Long.toHexString(s.value));
                    }
                }
                text.append('\n');
            } else if (f.number == 14 || f.number == 15) {
                text.append(f.text()).append('\n');
            }
        }
        for (Field f = new Field(data); f.next(); ) {
            if (f.number == 16) {
                thread(text, f.bytes, crashed);
            }
        }
    }

    /** One entry of the threads map, when it is the thread that crashed. */
    private static void thread(StringBuilder text, byte[] entry, long crashed) {
        long id = 0;
        byte[] thread = new byte[0];
        for (Field f = new Field(entry); f.next(); ) {
            if (f.number == 1) {
                id = f.value;
            } else if (f.number == 2) {
                thread = f.bytes;
            }
        }
        if (id != crashed) {
            return;
        }
        for (Field f = new Field(thread); f.next(); ) {
            if (f.number == 2) {
                text.append("thread ").append(f.text()).append('\n');
            } else if (f.number == 4) {
                long pc = 0;
                String function = "";
                String file = "";
                for (Field frame = new Field(f.bytes); frame.next(); ) {
                    if (frame.number == 1) {
                        pc = frame.value;
                    } else if (frame.number == 4) {
                        function = frame.text();
                    } else if (frame.number == 6) {
                        file = frame.text();
                    }
                }
                text.append("  ").append(Long.toHexString(pc)).append(' ')
                        .append(file.substring(file.lastIndexOf('/') + 1)).append(' ')
                        .append(function).append('\n');
            }
        }
    }

    /** Walks a protobuf message's fields. */
    private static final class Field {
        private final byte[] data;
        private int at;
        int number;
        long value;
        byte[] bytes = new byte[0];

        Field(byte[] data) {
            this.data = data;
        }

        boolean next() {
            if (at >= data.length) {
                return false;
            }
            long key = varint();
            number = (int) (key >>> 3);
            switch ((int) key & 7) {
                case 0:
                    value = varint();
                    break;
                case 1:
                    at += 8;
                    break;
                case 2:
                    int length = (int) varint();
                    bytes = java.util.Arrays.copyOfRange(data, at, at + length);
                    at += length;
                    break;
                case 5:
                    at += 4;
                    break;
                default:
                    throw new IllegalArgumentException("wire type " + (key & 7));
            }
            return true;
        }

        String text() {
            return new String(bytes, StandardCharsets.UTF_8);
        }

        private long varint() {
            long result = 0;
            for (int shift = 0; ; shift += 7) {
                byte b = data[at++];
                result |= (long) (b & 0x7f) << shift;
                if (b >= 0) {
                    return result;
                }
            }
        }
    }
}
