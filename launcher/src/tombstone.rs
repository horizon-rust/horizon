//! What Android recorded when the game crashed in native code, before it could log anything: a
//! protobuf (system/core/debuggerd/proto/tombstone.proto), of which this reads the few fields that
//! a report needs.

/// One field: its number, and its value as a number or as bytes.
struct Field<'a> {
    number: u64,
    value: u64,
    bytes: &'a [u8],
}

/// The fields of a message, up to the first that can't be read.
fn fields(mut data: &[u8]) -> impl Iterator<Item = Field<'_>> {
    std::iter::from_fn(move || {
        let key = varint(&mut data)?;
        let mut field = Field {
            number: key >> 3,
            value: 0,
            bytes: &[],
        };
        let skip = match key & 7 {
            0 => {
                field.value = varint(&mut data)?;
                0
            }
            1 => 8,
            2 => usize::try_from(varint(&mut data)?).ok()?,
            5 => 4,
            _ => return None,
        };
        (field.bytes, data) = data.split_at_checked(skip)?;
        Some(field)
    })
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut all = 0;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = data.split_first()?;
        *data = rest;
        all |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(all);
        }
    }
    None
}

fn string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The signal, the abort message and the crashed thread's backtrace, a line each.
pub fn text(record: &[u8]) -> String {
    let mut lines = Vec::new();
    let mut crashed = 0;
    for field in fields(record) {
        match field.number {
            6 => crashed = field.value,
            10 => {
                let mut line = String::from("signal");
                for part in fields(field.bytes) {
                    match part.number {
                        2 | 4 => line += &format!(" {}", string(part.bytes)),
                        9 => line += &format!(" at {:#x}", part.value),
                        _ => {}
                    }
                }
                lines.push(line);
            }
            14 | 15 => {
                let cause = |f: Field<'_>| (f.number == 1).then(|| string(f.bytes));
                let text = string(field.bytes);
                // The abort message is a string; a cause is a message with one.
                lines.push(if field.number == 14 {
                    text
                } else {
                    fields(field.bytes).find_map(cause).unwrap_or(text)
                });
            }
            _ => {}
        }
    }
    for entry in fields(record).filter(|f| f.number == 16) {
        let id = fields(entry.bytes).find(|f| f.number == 1);
        let thread = fields(entry.bytes).find(|f| f.number == 2);
        if let Some(thread) = thread.filter(|_| id.is_some_and(|id| id.value == crashed)) {
            backtrace(thread.bytes, &mut lines);
        }
    }
    lines.join("\n")
}

fn backtrace(thread: &[u8], lines: &mut Vec<String>) {
    for field in fields(thread) {
        match field.number {
            2 => lines.push(format!("thread {}", string(field.bytes))),
            4 => {
                let (mut at, mut function, mut file) = (0, String::new(), String::new());
                for part in fields(field.bytes) {
                    match part.number {
                        1 => at = part.value,
                        4 => function = string(part.bytes),
                        6 => file = string(part.bytes),
                        _ => {}
                    }
                }
                let file = file.rsplit('/').next().unwrap_or_default();
                lines.push(format!("  {at:x} {file} {function}"));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    /// Written by hand from tombstone.proto.
    #[test]
    fn a_record_gives_its_signal_and_the_crashed_threads_frames() {
        let part = |number: u8, bytes: &[u8]| {
            let mut all = vec![number << 3 | 2, bytes.len() as u8];
            all.extend(bytes);
            all
        };
        let long = |number: u8, bytes: &[u8]| {
            // Field 16: a key of two bytes.
            let mut all = vec![(number << 3 | 2) | 0x80, number >> 4, bytes.len() as u8];
            all.extend(bytes);
            all
        };
        let frame = [
            vec![1 << 3, 0xac, 0x02],
            part(4, b"play"),
            part(6, b"/data/app/libgame.so"),
        ];
        let thread = |id: u8| {
            let inside = [part(2, b"main"), part(4, &frame.concat())].concat();
            long(16, &[vec![1 << 3, id], part(2, &inside)].concat())
        };
        let signal = [part(2, b"SIGSEGV"), vec![9 << 3, 0x10]].concat();
        let record = [vec![6 << 3, 7], part(10, &signal), thread(3), thread(7)];
        assert_eq!(
            super::text(&record.concat()),
            "signal SIGSEGV at 0x10\nthread main\n  12c libgame.so play"
        );
        assert_eq!(super::text(&[0xff; 12]), "");
    }
}
