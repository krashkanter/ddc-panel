# ddc-panel

Monitor control panel over DDC/CI. Built with Rust and GPUI.

Runs on Windows, Linux and macOS.

## Build

```
cargo build --release
```

Linux needs the `i2c-dev` module and read/write access to `/dev/i2c-*`.

## License

MIT
