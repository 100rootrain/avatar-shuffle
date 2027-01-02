# avatar-shuffle

[한국어](README.md)

Upload a few photos and your GitHub profile picture changes to a random one on a schedule, from every 30 minutes to every 24 hours. It keeps changing while your PC is off.

![Main window: the current photo and the time left until the next change on the left, your photos on the right](docs/main.png)

The app runs on Windows and on Macs with Apple silicon, and its interface is in Korean only.

## How it works

GitHub shows your [Gravatar](https://gravatar.com) when your account has no uploaded profile picture. The app does two things:

- crops your photos to squares and uploads them to your own Gravatar
- deploys a small program (a Worker) to your own [Cloudflare](https://workers.cloudflare.com) account, which picks one of the photos on schedule

Free accounts are enough for both, and the app never signs in to GitHub. Every photo is shown once before the order is shuffled again, and the same photo never appears twice in a row.

## Requirements

- A PC with Windows 10 or 11 (64-bit), or a Mac with Apple silicon (M1 or later) and macOS 12 or later
- A [Gravatar account](https://gravatar.com) for the email address you use on GitHub
- A [Cloudflare account](https://dash.cloudflare.com/sign-up)

## Install

### Windows

Download `avatar-shuffle.exe` from the [latest release](https://github.com/100rootrain/avatar-shuffle/releases/latest) and run it. There is no installer. The app is not code-signed, so if `Windows protected your PC` appears, click `More info` and then `Run anyway`.

To update, just download the new file. Your connections are kept.

### Mac

1. Download `avatar-shuffle_<version>_aarch64.dmg` from the [latest release](https://github.com/100rootrain/avatar-shuffle/releases/latest), open it, and drag `avatar-shuffle` to the `Applications` folder.
2. Open `avatar-shuffle` from the Applications folder. The app is not signed by an Apple developer, so macOS refuses to open it the first time. Click `Open Anyway` under `Privacy & Security` in `System Settings`.

To update, replace the app in the Applications folder with the new one. Your connections are kept, but the first time you open the new version, macOS asks whether it may use the information stored in your keychain. Enter your Mac login password and click `Always Allow`. If you click `Deny`, the connect screen appears. Do not connect again: quit the app, open it once more and click `Always Allow`.

## Connect once

1. **GitHub**: in your [profile settings](https://github.com/settings/profile), click `Edit` on the picture and choose `Revert to Gravatar`, or `Remove photo` if it is not there. GitHub ignores Gravatar while you have an uploaded picture.
2. **Gravatar**: create an application on the [developer page](https://gravatar.com/developers/applications) with `http://localhost` as the redirect URL. Enter your GitHub email address, the Client ID and the Client Secret in the app, press `Gravatar 연결…` and approve it in the browser.
3. **Cloudflare**: press `Cloudflare에서 토큰 만들기` and create a token with `Workers Scripts: Edit` and `Account Settings: Read` for one account. Paste it and press `Cloudflare 연결`.
4. Press `시작` (Start) and add at least two photos.

## If the picture does not change

- GitHub caches pictures for about an hour. If Gravatar already shows the new photo, wait a little. With a 30-minute schedule some photos may never appear on GitHub.
- Check that no picture is uploaded to GitHub itself, and that the email address in the app is one you use on GitHub. If you have several, try the primary one.
- If the bottom bar says `정해둔 시각에 사진이 바뀌지 않았습니다.` (the photo did not change on time), press `다시 적용`. If that does not help, open the logs of `avatar-shuffle` under Workers & Pages in Cloudflare.

## What is stored

| Where | What |
| --- | --- |
| Windows Credential Manager or the Mac keychain on this computer | Gravatar token, Cloudflare token, SHA-256 hash of your email address, schedule |
| Your Cloudflare Worker | Gravatar token (as an encrypted secret), SHA-256 hash of your email address, schedule |
| Your Gravatar | The photos you upload. Anyone can see the one in use |

The Client Secret is used only while connecting and is not stored. Photos are re-encoded before upload, so details such as the location where they were taken are removed. The app talks to Gravatar (WordPress.com) and Cloudflare, and nothing else.

If you connect the same accounts on two computers, each computer stores its own schedule, and the photo changes on the schedule that was applied last.

## Remove

1. Delete `avatar-shuffle` under Workers & Pages in Cloudflare, and delete the API token. If you switched to another Cloudflare account, delete it in the old account too.
2. Delete the connections stored on your computer.
   - Windows: in Credential Manager, under `Windows Credentials`, remove `zed:url=https://github.com/100rootrain/avatar-shuffle`. The `zed:url=` prefix comes from the UI library.
   - Mac: run `security delete-internet-password -s https://github.com/100rootrain/avatar-shuffle` in Terminal.
3. Delete the application on the Gravatar developer page.
4. Delete `avatar-shuffle.exe`. On a Mac, delete `avatar-shuffle` from the Applications folder.

## Development

You need [Rust](https://rustup.rs), plus the C++ tools from [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) on Windows or the Command Line Tools (`xcode-select --install`) on a Mac. The full Xcode is not required.

```sh
cargo run --release                  # use it with your real accounts
cargo run --example preview          # see the UI with a fake server, no accounts needed
cargo test
node --test worker/worker.test.mjs
```

To publish a new version, raise `version` in `Cargo.toml` (`cargo check` updates `Cargo.lock`), merge it, and run the `릴리스` (release) workflow from the Actions tab or with `gh workflow run release.yml`. It builds `avatar-shuffle.exe` and the dmg for Mac, and publishes them as a release.

The UI is built with [GPUI Kit](https://gpui-kit.com).

## License

[MIT](LICENSE). Icons are from [Lucide](https://lucide.dev) (ISC). The licenses of the libraries inside the executable are in `THIRD-PARTY-LICENSES.txt` on the release page.
