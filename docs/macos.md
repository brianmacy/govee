# macOS: permissions, signing and the firewall

These details aren't specific to Govee, but each cost time to work out.

## Bluetooth permission (TCC)

macOS kills a process that touches Bluetooth unless the process declares why it
needs it. It exits with status 134 (SIGABRT) and no useful message. The fix
has two parts:

1. **Usage string in the binary.** A command-line tool has no app bundle, so
   `build.rs` embeds `Info.plist` in the binary's `__TEXT,__info_plist`
   section (`-sectcreate`) for both bins and examples. The plist sets
   `NSBluetoothAlwaysUsageDescription`, plus `CFBundleIdentifier`.
2. **The right process asks.** macOS attributes the request to the
   "responsible" app. Started from Terminal, Terminal is asked. Started by
   launchd (the daemon, or `launchctl submit`), the binary itself is asked.
   Started from inside another app's shell (an IDE, or an AI agent's sandbox),
   the request may be attributed to that app and abort. Run Bluetooth commands
   from Terminal or launchd.

To test from an agent's shell, run it as a one-off launchd job:

```sh
launchctl submit -l govee-once -o /tmp/out.txt -e /tmp/out.txt -- "$PWD/target/release/govee-ctl" "$PWD/config.yaml" state
sleep 25; launchctl remove govee-once; cat /tmp/out.txt
```

## Signing, so the permission sticks

macOS ties the Bluetooth permission to the code signature. An ad-hoc signature
changes with every build, so every rebuild prompts again. `build.sh` re-signs
the release binary with a stable identity (`$GOVEE_SIGN_IDENTITY`, or the
first code-signing identity in your keychain), with identifier
`com.github.govee-ctl`. Then you approve once. With no identity it warns and
leaves the ad-hoc signature.

Every other binary built on the SDK, such as `cargo run --example ...` or your
own program, is a different app to macOS and gets its own prompt. Revoke old
ones in System Settings → Privacy & Security → Bluetooth.

## Local Network permission

The first time a process sends to a LAN address, macOS asks whether it may
"find devices on your local network". Until you answer, sends fail with
`No route to host` (os error 65). The binary's `Info.plist` has
`NSLocalNetworkUsageDescription` so the prompt explains itself. Like Bluetooth,
the answer is tied to the signature.

## Firewall

"Block all incoming connections" drops all unsolicited incoming UDP, including
Govee's LAN replies on port 4002. Commands still work, and Bluetooth reads
state instead. See [lan.md](lan.md).

## launchd

`install-launchd.sh` builds, signs, writes
`~/Library/LaunchAgents/com.github.govee-ctl.plist` (RunAtLoad, KeepAlive,
log at `~/Library/Logs/govee-ctl.log`) and (re)loads it. The daemon reads its
config at start, so re-run the script after changing the config or code.
