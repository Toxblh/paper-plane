# ALT Hub manifest

`io.github.toxblh.Strizh.yml` is the Flatpak manifest for [ALT Hub](https://alt-hub.altlinux.team/site/),
the Flatpak catalogue of ALT Linux. It is the one file a submission consists of:
a pull request into the `new-pr` branch of `alt-hub/packages` on altlinux.space,
titled `Add io.github.toxblh.Strizh`.

It differs from the development manifest (`../io.github.toxblh.Strizh.Devel.json`):

- runtime `org.altlinux.GNOME.Platform` / `org.altlinux.GNOME.Sdk`, with the SDK
  extensions `rust-stable` (cargo) and `llvm21` (libclang for bindgen);
- GTK, libadwaita and blueprint-compiler come from the runtime (GTK 4.24,
  libadwaita 1.10, blueprint-compiler 0.22), so the optional GTK patches of
  `../patches/` are not applied;
- release profile: application id `io.github.toxblh.Strizh`, binary `strizh`;
- the application is built from a commit of the GitHub repository.

Before a submission set `commit:` of the last module (`strizh`) to the commit to
publish; it must be pushed to GitHub.

## How it was tested

Built on 2026-12-30 with flatpak-builder 1.4.12 in a Fedora 44 aarch64 virtual
machine against the aarch64 runtime of ALT Hub. That runtime exists only as
branch `20261118`, so the test changed `runtime-version` to it; the manifest
itself names `20261209`, which ALT Hub has for x86_64 only. The x86_64 build
that ALT Hub CI makes was not run.

```sh
flatpak remote-add --user alt-hub-community \
    https://alt-hub.altlinux.team/site/repos/alt-hub-community.flatpakrepo
flatpak install --user alt-hub-community \
    org.altlinux.GNOME.Sdk//20261118 org.altlinux.GNOME.Platform//20261118 \
    org.altlinux.Sdk.Extension.rust-stable//sisyphus \
    org.altlinux.Sdk.Extension.llvm21//sisyphus
mkdir -p /tmp/strizh && sed "s/20261209/20261118/" io.github.toxblh.Strizh.yml > /tmp/strizh/io.github.toxblh.Strizh.yml
cd /tmp/strizh
flatpak-builder --user --disable-rofiles-fuse --force-clean --jobs=4 \
    --repo=repo app io.github.toxblh.Strizh.yml
flatpak remote-add --user --no-gpg-verify strizh-test repo
flatpak install --user strizh-test io.github.toxblh.Strizh
flatpak run --env=PAPER_PLANE_DEMO=1 io.github.toxblh.Strizh
```

The installed application (62 MB) was started under a headless sway, in demo
mode and the way ALT Hub CI starts it (no network, no session bus, cairo
renderer); in both cases the window came up.
