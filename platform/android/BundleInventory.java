// Run by xtask in JDK source-file mode with AGP's bundletool classpath, outside the app.
// Read bundletool's own targeting schema instead of inferring variants from APK filenames.
import com.android.bundle.Commands.BuildApksResult;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

class BundleInventory {
    public static void main(String[] args) throws IOException {
        Path assets = Path.of(args[0]);
        Path unpacked = Path.of(args[2]);
        checkAssets(assets, Path.of(args[1]), "base/assets/");
        try (var toc = Files.newInputStream(unpacked.resolve("toc.pb"))) {
            for (var variant : BuildApksResult.parseFrom(toc).getVariantList()) {
                var sdk = variant.getTargeting().getSdkVersionTargeting();
                if (sdk.getValueCount() != 1 || !sdk.getValue(0).hasMin()) {
                    throw new IOException("missing or ambiguous SDK targeting: " + sdk);
                }
                String master = null;
                String nativeCode = null;
                for (var set : variant.getApkSetList()) {
                    if (!set.getModuleMetadata().getName().equals("base")) {
                        throw new IOException("unexpected module in APK set");
                    }
                    for (var apk : set.getApkDescriptionList()) {
                        String path = apk.getPath();
                        if (!path.matches("splits/[A-Za-z0-9_.-]+\\.apk")) {
                            throw new IOException("unexpected base split path " + path);
                        }
                        if (apk.getSplitApkMetadata().getIsMasterSplit()) {
                            if (master != null) throw new IOException("extra master " + path);
                            master = path;
                        }
                        if (apk.getTargeting().hasAbiTargeting()) {
                            if (nativeCode != null) throw new IOException("extra ABI split " + path);
                            nativeCode = path;
                        }
                    }
                }
                if (master == null || nativeCode == null) {
                    throw new IOException("missing base or ABI split for SDK " + sdk);
                }
                checkAssets(assets, unpacked.resolve(master), "assets/");
                System.out.println(sdk.getValue(0).getMin().getValue() + " " + master + " " + nativeCode);
            }
        }
    }

    // Both notices and the complete staged cook must reach every device byte for byte.
    // Stream large packs in fixed-size chunks. AGP may add its own assets outside content/.
    static void checkAssets(Path assets, Path archive, String prefix) throws IOException {
        Set<String> expected = new HashSet<>();
        try (var files = Files.walk(assets)) {
            files.filter(Files::isRegularFile).forEach(path ->
                expected.add(assets.relativize(path).toString().replace('\\', '/')));
        }
        byte[] staged = new byte[65536];
        byte[] delivered = new byte[staged.length];
        try (var zip = new ZipFile(archive.toFile())) {
            var entries = zip.entries();
            while (entries.hasMoreElements()) {
                var entry = entries.nextElement();
                if (entry.isDirectory() || !entry.getName().startsWith(prefix)) continue;
                String name = entry.getName().substring(prefix.length());
                if (!name.equals("NOTICES.txt") && !name.startsWith("content/")) continue;
                if (!expected.remove(name)) throw new IOException(archive + ": unexpected " + name);
                // Installed pack reads seek to compressed blocks inside the pack.
                if (prefix.equals("assets/") && name.endsWith(".spack")
                        && entry.getMethod() != ZipEntry.STORED) {
                    throw new IOException(archive + ": compressed pack " + name);
                }
                try (var source = Files.newInputStream(assets.resolve(name));
                     var actual = zip.getInputStream(entry)) {
                    int count;
                    do {
                        count = source.readNBytes(staged, 0, staged.length);
                        if (actual.readNBytes(delivered, 0, delivered.length) != count
                                || !Arrays.equals(staged, 0, count, delivered, 0, count)) {
                            throw new IOException(archive + ": changed " + name);
                        }
                    } while (count != 0);
                }
            }
        }
        if (!expected.isEmpty()) throw new IOException(archive + ": missing " + expected);
    }
}
