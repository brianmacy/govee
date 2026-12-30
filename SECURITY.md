# Security

## Reporting a weakness

Please do not open a public issue. Use **Security → Report a vulnerability** on this repository's page, which only the
maintainer can read, or email brianmacy@gmail.com. Say which version you use, what somebody could do, and how to see it.
This is a personal project, so an answer can take some days.

## The ESP32 board

- **Who can use it:** its API is HTTPS only, and every request needs a token of 256 random bits. Without it the answer is
  401 and nothing else. Whoever has the token can do everything, including installing firmware, which is not signed.
- **Is it really the board:** `govee-ctl` accepts only the certificate that `board setup` made for this board.
- **Where it listens:** on your home network. Do not forward a port to it from the internet.
- **Where the secrets are:** the Wi-Fi password, token, certificate and key are in the credentials file on your computer,
  readable only by you, and in the board. They are not in the firmware file, the log or any answer of the API.
- **Not protected:** anyone holding the board can read those secrets over USB, because its storage is not encrypted.
  Keep it out of reach.

If the board is lost, or somebody may have the token:

1. Change your Wi-Fi password if they may have had the board.
2. Delete `token`, `certificate` and `key` (with their values) from the credentials file, and put in the new Wi-Fi password.
3. Run `govee-ctl config.yaml board setup`, which makes new ones.
4. Connect the board over USB and run `firmware/flash.sh --setup config.yaml`. The old token and certificate stop working.

## Which versions get fixes

The `main` branch only.
