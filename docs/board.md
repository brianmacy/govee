# The ESP32 light board

A Seeed Studio XIAO ESP32C6 near the lights, meant to run them by itself. So far
its firmware joins Wi-Fi, keeps the time, answers over HTTPS and updates over
Wi-Fi. It does not control the lights yet.

## Set it up, once, over USB

You need ESP-IDF's tools (the first build fetches them), `espflash`, and the Rust
toolchain in `firmware/rust-toolchain.toml` with `rust-src`.

1. Add the `board:` section from `config.example.yaml` to your `config.yaml`.
2. Run `govee-ctl config.yaml board setup`. It creates the credentials file with a
   new token and certificate. Type your 2.4 GHz Wi-Fi name and password into it.
3. Plug the board in and run `firmware/flash.sh --setup config.yaml`.
4. Look for `on Wi-Fi at <address>` in `espflash monitor`. Put that address in the
   credentials file, and reserve it for the board in your router (it appears there
   as `govee-board`).

After that the board only needs power.

## Use it

| Command | Does |
|---|---|
| `govee-ctl config.yaml board status` | Version, time, next night, signal, memory, last error |
| `govee-ctl config.yaml board log` | The latest 100 events since the start |
| `govee-ctl config.yaml board update <file>` | Sends new firmware and sees it through its trial |

They work from any Mac that has `govee-ctl`, the config with the files it names,
and the credentials file (mode 600). The firmware file holds no private details,
so building it and sending it can happen on different Macs.

## Update it over Wi-Fi

```bash
firmware/build.sh
govee-ctl config.yaml board update firmware/target/riscv32imac-esp-espidf/release/govee-board.bin
```

The new version goes to the spare slot and starts on trial. It stays only once
it is on Wi-Fi and has answered a request with the right token, which `board
update` sends. If it crashes, loses power, or hasn't done so within 10 minutes,
the board returns to the old version. A damaged, cut-off or wrong file is refused
and nothing changes.

The partition table, the bootloader and the credentials can only be changed over USB.

## Security

Only HTTPS, only with the token, and `govee-ctl` accepts only this board's own
certificate. Someone holding the board can read the Wi-Fi password and token out of
it over USB, so keep it indoors or out of reach.
