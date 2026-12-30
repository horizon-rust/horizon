package dev.horizon.android;

import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsContract.Root;
import android.provider.DocumentsProvider;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;

/**
 * Shows the game folder (worlds, mods, packs, screenshots, options) in the phone's file manager,
 * as "Horizon" beside the other places. Android lets only its document picker in; the player picks
 * what another app gets.
 */
public final class FilesProvider extends DocumentsProvider {
    private static final String ROOT = "game";
    private static final String[] ROOTS = {Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID,
        Root.COLUMN_TITLE, Root.COLUMN_FLAGS, Root.COLUMN_ICON};
    private static final String[] DOCUMENTS = {Document.COLUMN_DOCUMENT_ID,
        Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE,
        Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS};

    @Override
    public boolean onCreate() {
        return true;
    }

    /** Opens {@code file} in another app; null for one outside the game folder. */
    static Intent show(Context context, File file) {
        File files = context.getFilesDir();
        if (!file.getPath().startsWith(new File(files, ROOT).getPath())) {
            return null;
        }
        String id = file.getPath().substring(files.getPath().length() + 1);
        return new Intent(Intent.ACTION_VIEW)
                .setDataAndType(DocumentsContract.buildDocumentUri(
                        context.getPackageName() + ".files", id), type(file))
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    }

    private File base() {
        return new File(getContext().getFilesDir(), "game");
    }

    /** An id is the path from the game folder: {@code game/saves/World}. */
    private File file(String id) throws FileNotFoundException {
        try {
            File base = base().getCanonicalFile();
            File file = new File(base.getParentFile(), id).getCanonicalFile();
            if (file.equals(base) || file.getPath().startsWith(base.getPath() + "/")) {
                return file;
            }
        } catch (IOException e) {
            throw new FileNotFoundException(e.toString());
        }
        throw new FileNotFoundException(id);
    }

    private static String child(String parent, String name) {
        return parent + "/" + name;
    }

    @Override
    public Cursor queryRoots(String[] columns) {
        MatrixCursor roots = new MatrixCursor(columns != null ? columns : ROOTS);
        roots.newRow().add(Root.COLUMN_ROOT_ID, ROOT).add(Root.COLUMN_DOCUMENT_ID, ROOT)
                .add(Root.COLUMN_TITLE, getContext().getString(R.string.app_name))
                .add(Root.COLUMN_ICON, R.mipmap.icon)
                .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE | Root.FLAG_LOCAL_ONLY
                        | Root.FLAG_SUPPORTS_IS_CHILD);
        return roots;
    }

    @Override
    public Cursor queryDocument(String id, String[] columns) throws FileNotFoundException {
        MatrixCursor one = new MatrixCursor(columns != null ? columns : DOCUMENTS);
        row(one, id);
        return one;
    }

    @Override
    public Cursor queryChildDocuments(String id, String[] columns, String order)
            throws FileNotFoundException {
        MatrixCursor all = new MatrixCursor(columns != null ? columns : DOCUMENTS);
        String[] names = file(id).list();
        for (String name : names == null ? new String[0] : names) {
            try {
                row(all, child(id, name));
            } catch (FileNotFoundException e) {
                // A link that leads out of the game folder.
            }
        }
        all.setNotificationUri(getContext().getContentResolver(), children(id));
        return all;
    }

    private void row(MatrixCursor to, String id) throws FileNotFoundException {
        File file = file(id);
        boolean folder = file.isDirectory();
        int flags = folder ? Document.FLAG_DIR_SUPPORTS_CREATE : Document.FLAG_SUPPORTS_WRITE;
        if (!id.equals(ROOT)) {
            flags |= Document.FLAG_SUPPORTS_DELETE | Document.FLAG_SUPPORTS_RENAME;
        }
        to.newRow().add(Document.COLUMN_DOCUMENT_ID, id)
                .add(Document.COLUMN_DISPLAY_NAME, id.equals(ROOT)
                        ? getContext().getString(R.string.app_name) : file.getName())
                .add(Document.COLUMN_MIME_TYPE, type(file))
                .add(Document.COLUMN_SIZE, folder ? null : file.length())
                .add(Document.COLUMN_LAST_MODIFIED, file.lastModified())
                .add(Document.COLUMN_FLAGS, flags);
    }

    private static String type(File file) {
        if (file.isDirectory()) {
            return Document.MIME_TYPE_DIR;
        }
        String name = file.getName();
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(
                name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT));
        return type != null ? type : "application/octet-stream";
    }

    @Override
    public String getDocumentType(String id) throws FileNotFoundException {
        return type(file(id));
    }

    @Override
    public boolean isChildDocument(String parent, String id) {
        return id.startsWith(parent + "/");
    }

    @Override
    public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal stop)
            throws FileNotFoundException {
        return ParcelFileDescriptor.open(file(id), ParcelFileDescriptor.parseMode(mode));
    }

    @Override
    public String createDocument(String parent, String type, String name)
            throws FileNotFoundException {
        int dot = name.lastIndexOf('.');
        String stem = dot > 0 ? name.substring(0, dot) : name;
        String end = dot > 0 ? name.substring(dot) : "";
        String id = child(parent, name);
        for (int i = 1; file(id).exists(); i++) {
            id = child(parent, stem + " (" + i + ")" + end);
        }
        try {
            boolean made = type.equals(Document.MIME_TYPE_DIR) ? file(id).mkdir()
                    : file(id).createNewFile();
            if (!made) {
                throw new FileNotFoundException(id);
            }
        } catch (IOException e) {
            throw new FileNotFoundException(e.toString());
        }
        changed(parent);
        return id;
    }

    @Override
    public String renameDocument(String id, String name) throws FileNotFoundException {
        String parent = id.substring(0, id.lastIndexOf('/'));
        String to = child(parent, name);
        if (name.indexOf('/') >= 0 || file(to).exists() || !file(id).renameTo(file(to))) {
            throw new FileNotFoundException(to);
        }
        changed(parent);
        return to;
    }

    @Override
    public void deleteDocument(String id) throws FileNotFoundException {
        if (id.equals(ROOT) || !delete(file(id))) {
            throw new FileNotFoundException(id);
        }
        changed(id.substring(0, id.lastIndexOf('/')));
    }

    private static boolean delete(File file) {
        // A link is deleted, never what it leads to.
        File[] inside = java.nio.file.Files.isSymbolicLink(file.toPath()) ? null
                : file.listFiles();
        for (File each : inside == null ? new File[0] : inside) {
            if (!delete(each)) {
                return false;
            }
        }
        return file.delete();
    }

    private android.net.Uri children(String id) {
        return DocumentsContract.buildChildDocumentsUri(
                getContext().getPackageName() + ".files", id);
    }

    private void changed(String parent) {
        getContext().getContentResolver().notifyChange(children(parent), null);
    }
}
