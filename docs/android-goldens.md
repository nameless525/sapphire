# Mobile textures on Android Vulkan

Run this check alongside the Metal goldens when a mobile texture or sampling change lands. The two mobile-cook scenes from [the golden manifest](../tests/golden/scenes.ron) cover the face's ramps and masks (`cook-face-mobile-low`) and close terrain layers (`cook-pit-mobile-low`). The hosted software rasterizers cannot establish ASTC coverage.

Use a physical Android test phone connected by USB, an Android build host and the device slot. The command installs or replaces the development sandbox APK on the named phone, keeping its data. It includes the mobile cook and CI benchmark packs. The screenshots go through the sandbox's offscreen capture with live link and hot reload off. Use an existing reference directory for this phone and a new output directory for every run.

```sh
cargo xtask golden-android --device "$ANDROID_SERIAL" --references "$approved" --out "$new_run"
```

Save `report.txt`, both PNGs and both `.adapter.txt` files alongside the Metal report for the same commit. Record that commit and the reference revision. Require exit zero, both named scenes with `gates=pass`, the phone model, mobile cook, Vulkan backend, ASTC enabled and matching GPU and driver records. Missing captures, unsupported hardware or absent references leave coverage open. Keep the command's error output if the run stops before writing a report.

For the first reference set use an empty reference directory on a reviewed base revision. Both captures are kept and the command fails for missing references. Review each PNG and its adapter record on that device. Keep the approved pairs under their original names in a separate directory for that GPU and driver. The command never updates them. A changed GPU or driver needs its own review.

Before accepting this lane, repeat the original for a pass. In a disposable checkout change a visible mobile face texture enough to alter a patch of the image, cook and run against the same references, and require a FLIP failure for the face. Restore the input and require both scenes to pass again. Record the changed input and the three reports. An emulator or a GPU without ASTC must yield missing coverage.
