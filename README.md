# avatar-shuffle

[English](README.en.md)

사진을 여러 장 올려두면 GitHub 프로필 사진이 정한 주기마다 무작위로 바뀝니다. 주기는 30분부터 24시간까지 고를 수 있고, PC를 꺼도 계속 바뀝니다.

![메인 화면. 왼쪽에 지금 사진과 다음 교체까지 남은 시간, 오른쪽에 올려둔 사진이 있다](docs/main.png)

## 어떻게 바뀌나요

GitHub는 프로필 사진을 따로 올리지 않은 계정에 [Gravatar](https://gravatar.com) 사진을 보여줍니다. 그래서 이 앱은 두 가지를 합니다.

- 사진을 정사각형으로 잘라 내 Gravatar에 올립니다.
- 시간마다 그중 하나를 고르는 작은 프로그램(Worker)을 내 [Cloudflare](https://workers.cloudflare.com) 계정에 올립니다.

둘 다 무료 계정이면 됩니다. GitHub에는 로그인하지 않습니다. 모든 사진이 한 번씩 나온 뒤에 순서를 새로 섞고, 같은 사진이 이어서 나오지 않습니다.

## 준비물

- Windows 10 또는 11 (64비트) PC, 또는 macOS 12 이상인 Apple Silicon(M1 이상) Mac
- GitHub에 등록한 이메일로 만든 [Gravatar 계정](https://gravatar.com)
- [Cloudflare 계정](https://dash.cloudflare.com/sign-up)

## 설치

### Windows

[릴리스](https://github.com/100rootrain/avatar-shuffle/releases/latest)에서 `avatar-shuffle.exe`를 내려받아 실행합니다. 따로 설치하는 과정은 없습니다. 코드 서명이 없어 `Windows의 PC 보호`가 뜨면 `추가 정보`를 누르고 `실행`을 누릅니다.

새 버전이 나오면 파일만 새로 받으면 됩니다. 연결 정보는 그대로 남습니다.

### Mac

1. [릴리스](https://github.com/100rootrain/avatar-shuffle/releases/latest)에서 `avatar-shuffle_<버전>_aarch64.dmg`를 내려받아 열고, `avatar-shuffle`을 `Applications`(응용 프로그램) 폴더로 끌어 옮깁니다.
2. 응용 프로그램 폴더에서 `avatar-shuffle`을 엽니다. 애플 개발자 서명이 없어 처음에는 열 수 없다는 안내가 뜹니다. `시스템 설정`의 `개인정보 보호 및 보안`에서 `그래도 열기`를 누릅니다.

새 버전이 나오면 응용 프로그램 폴더의 앱을 새것으로 바꿉니다. 연결 정보는 그대로 남지만, 처음 열 때 macOS가 키체인에 저장된 정보를 써도 되는지 묻습니다. Mac 로그인 암호를 넣고 `항상 허용`을 누르세요. `거부`를 누르면 연결 화면이 나옵니다. 다시 연결하지 말고 앱을 껐다 켜서 `항상 허용`을 누르면 됩니다.

## 처음 한 번 연결하기

1. **GitHub**: [프로필 설정](https://github.com/settings/profile)에서 사진의 `Edit`를 누르고 `Revert to Gravatar`를 고릅니다. 없으면 `Remove photo`를 고릅니다. 직접 올린 사진이 있으면 Gravatar 사진이 보이지 않습니다.
2. **Gravatar**: [개발자 화면](https://gravatar.com/developers/applications)에서 앱을 만듭니다. Redirect URL에는 `http://localhost`를 넣습니다. GitHub에 등록한 이메일과, 만든 앱의 Client ID와 Client Secret을 avatar-shuffle에 넣고 `Gravatar 연결…`을 누른 뒤 브라우저에서 승인합니다.
3. **Cloudflare**: `Cloudflare에서 토큰 만들기`를 눌러 토큰을 만듭니다. 권한은 `Workers 스크립트: 편집`과 `계정 설정: 읽기`이고, 계정은 하나만 고릅니다. 토큰을 넣고 `Cloudflare 연결`을 누릅니다.
4. `시작`을 누르고 사진을 두 장 이상 추가합니다.

## 사진이 바뀌지 않으면

- GitHub는 사진을 1시간쯤 저장해 둡니다. Gravatar에서는 바뀌었는데 GitHub만 그대로면 조금 기다리세요. 주기가 30분이면 일부 사진은 GitHub에서 안 보일 수 있습니다.
- GitHub에 직접 올린 사진이 있는지, 앱에 넣은 이메일이 GitHub에 등록한 이메일인지 확인하세요. 이메일이 여러 개면 기본 이메일로 해보세요.
- 앱 아래쪽에 `정해둔 시각에 사진이 바뀌지 않았습니다.`가 보이면 `다시 적용`을 누르세요. 그래도 안 되면 Cloudflare의 Workers & Pages에서 `avatar-shuffle`의 로그를 보세요.

## 저장하는 정보

| 어디에 | 무엇을 |
| --- | --- |
| 이 컴퓨터의 Windows 자격 증명 관리자나 Mac 키체인 | Gravatar 토큰, Cloudflare 토큰, 이메일의 SHA-256 해시, 주기 |
| 내 Cloudflare Worker | Gravatar 토큰(암호화된 비밀 값), 이메일의 SHA-256 해시, 주기 |
| 내 Gravatar | 올린 사진. 지금 쓰는 사진은 누구나 볼 수 있습니다 |

Client Secret은 연결할 때만 쓰고 저장하지 않습니다. 사진은 새 파일로 만들어 올리므로 촬영 위치 같은 정보가 남지 않습니다. 앱은 Gravatar(WordPress.com)와 Cloudflare 말고는 아무 데도 접속하지 않습니다.

같은 계정을 컴퓨터 두 대에서 연결하면 주기는 컴퓨터마다 따로 저장되고, 사진은 마지막에 적용한 주기로 바뀝니다.

## 그만 쓰기

1. Cloudflare의 Workers & Pages에서 `avatar-shuffle`을 지우고, 만든 API 토큰도 지웁니다. 다른 Cloudflare 계정으로 바꿔 연결했다면 예전 계정에서도 지웁니다.
2. 컴퓨터에 저장한 연결 정보를 지웁니다.
   - Windows: 자격 증명 관리자의 `Windows 자격 증명`에서 `zed:url=https://github.com/100rootrain/avatar-shuffle`을 제거합니다. 앞의 `zed:url=`은 화면 라이브러리가 붙인 이름입니다.
   - Mac: 터미널에서 `security delete-internet-password -s https://github.com/100rootrain/avatar-shuffle`을 실행합니다.
3. Gravatar 개발자 화면에서 앱을 지웁니다.
4. `avatar-shuffle.exe`를 지웁니다. Mac에서는 응용 프로그램 폴더의 `avatar-shuffle`을 지웁니다.

## 개발

[Rust](https://rustup.rs)가 필요합니다. Windows에는 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)의 C++ 도구, Mac에는 Command Line Tools(`xcode-select --install`)도 있어야 합니다. 전체 Xcode는 없어도 됩니다.

```sh
cargo run --release                  # 실제 계정으로 쓰기
cargo run --example preview          # 계정 없이 가짜 서버로 화면 보기
cargo test
node --test worker/worker.test.mjs
```

새 버전을 올리려면 `Cargo.toml`의 `version`을 올리고(`Cargo.lock`은 `cargo check`가 맞춥니다) 머지한 뒤, Actions에서 `릴리스`를 실행합니다. `gh workflow run release.yml`로도 됩니다. `avatar-shuffle.exe`와 Mac용 dmg를 빌드해 릴리스에 올립니다.

화면은 [GPUI Kit](https://gpui-kit.com)으로 만들었습니다.

## 라이선스

[MIT](LICENSE). 아이콘은 [Lucide](https://lucide.dev)(ISC)입니다. 실행 파일에 들어간 라이브러리의 라이선스는 릴리스의 `THIRD-PARTY-LICENSES.txt`에 있습니다.
