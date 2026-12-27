# ddc-panel

Monitor control panel over DDC/CI. Built with Rust and GPUI.

![ddc-panel](docs/screenshot.png)

Runs on Windows, Linux and macOS.

Tested on a BenQ GW2291 only, for now.

## Terminal

```
ddc-panel --list
ddc-panel --set brightness=40 --set contrast=50
ddc-panel --set brightness=-10
ddc-panel --set input=hdmi
ddc-panel --profile Night
ddc-panel --get brightness
```

`ddc-panel --help` lists everything. On macOS, link the command into your `PATH`:

```
ln -s /Applications/ddc-panel.app/Contents/MacOS/ddc-panel ~/.local/bin/ddc-panel
```

## Build

```
cargo build --release
```

On macOS, `scripts/bundle-macos.sh` then makes `target/release/bundle/ddc-panel.app`.
It is not notarized, so allow a downloaded copy in System Settings, Privacy & Security.

Linux needs the `i2c-dev` module and read/write access to `/dev/i2c-*`.

## License

[GPL-3.0](LICENSE)
