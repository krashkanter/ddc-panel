# ddc-panel

Monitor control panel over DDC/CI. Built with Rust and GPUI.

![ddc-panel](docs/screenshot.png)

Runs on Windows, Linux and macOS.

Tested on a BenQ GW2291 only, for now.

## Build

```
cargo build --release
```

Linux needs the `i2c-dev` module and read/write access to `/dev/i2c-*`.

## License

[GPL-3.0](LICENSE)
