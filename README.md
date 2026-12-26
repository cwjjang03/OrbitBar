# OrbitBar

OrbitBar는 Rust와 Win32로 만든 Windows용 상단 상태 표시줄과 Dock입니다. 시스템 사용량과 네트워크 지연 시간을 보여 주고, 앱 전환과 트레이 조작을 지원합니다. Zebar나 WebView2 없이 실행할 수 있습니다.

## 빠른 시작

Windows x64에서 Rust MSVC 도구 체인과 Visual Studio C++ 빌드 도구를 설치한 뒤 저장소 루트에서 실행합니다.

```powershell
cargo build --release --locked
.\target\release\orbitbar.exe
```

실행하면 상단바가 주 화면의 작업 영역을 확보합니다. 설정에 따라 Windows 작업 표시줄이 숨겨질 수 있습니다. 상단 왼쪽 원에서 **OrbitBar 종료**를 선택하거나 `orbitbar.exe --quit`을 실행하면 종료합니다. 별도의 `--guard` 프로세스가 본체 종료 시 작업 표시줄을 복구합니다.

## 사용 방법

- 상단 왼쪽의 원을 누르면 전원, 다시 시작, 작업 관리자, 절전, OrbitBar 종료가 열립니다. 전원 조작과 앱 강제 종료는 확인을 거칩니다.
- CPU·GPU·VRAM·RAM 또는 그래프 아이콘을 누르면 최근 10분 그래프와 경고 기준이 열립니다. 3초 간격으로 최대 201개 표본을 보관하고, 15초가 지난 값은 숨깁니다. 임계값, 재알림, 해제 여유값은 변경 즉시 저장합니다.
- 트레이 펼치기에서 고정·숨김·순서와 기본 표시 개수를 변경합니다. 스피커는 음소거·볼륨·믹서·사운드 설정, 한영 버튼은 전경 앱의 한국어 IME, 종은 Windows 알림 센터를 제어합니다.
- 핑 검사는 Cloudflare의 `1.1.1.1`에만 IPv4 ICMP 요청을 보냅니다. 기본 간격은 0.5초입니다. 정밀 모드는 0.1초마다 검사하고 10분 뒤 기본 모드로 복귀합니다. 별도의 웹 연결 검사는 없습니다. 핑 응답이 없어도 인터넷이 연결되어 있을 수 있습니다.
- 상단바의 네트워크 아이콘이나 전송 속도를 누르면 현재 핑, 시작 이후 실패율 및 최근 기록을 볼 수 있습니다. 이전 대상의 기록은 기존 보관 정책에 따라 파일에 유지하고, 화면에는 Cloudflare 응답 실패와 감시 중단 기록만 표시합니다.
- 날짜를 누르면 2026·2027년 국내 공휴일을 볼 수 있습니다. iCloud를 연결하면 월별 일정도 표시됩니다. 방향키, Home·End, Page Up·Down, 오늘, 새로고침, Esc를 지원합니다. 다른 해의 공휴일이나 새 임시공휴일은 별도 데이터 갱신이 필요합니다.
- 주 화면 아래 중앙 24물리 픽셀로 포인터를 옮기면 Dock이 열립니다. 클릭은 열기·최소화·복원, Ctrl+클릭은 여러 창 순환, Shift+클릭 또는 가운데 클릭은 새로 실행합니다. 마우스를 올려 창별 미리보기와 닫기, 드래그로 정렬, 파일 놓기로 앱 열기를 이용합니다.
- Dock 아이콘과 창 미리보기를 선택하면 Windows의 기본 창 전환과 복원 동작을 사용합니다. 다른 앱이 같은 모니터를 전체화면으로 덮고 있으면 그 창을 최소화한 뒤 대상 창으로 전환합니다. 전환 도중 새 입력이 들어오거나 다른 앱을 선택하면 포커스 재시도를 중단합니다.
- Dock의 앱을 우클릭하면 새로 실행·다시 실행·종료·고정·창 목록·점프 목록이 표시됩니다. Windows와 각 앱에서 제공하는 항목만 나옵니다. 빈 공간을 우클릭하면 앱 추가, Windows 작업표시줄 설정, 배경 투명도 조절을 할 수 있습니다. 배경 투명도는 −와 +로 20~90% 사이에서 5%p씩 바뀝니다. 변경값은 즉시 적용되고 다음 로그인에도 유지됩니다.
- Ctrl+Alt+D로 Dock에 포커스를 옮기고 좌우 방향키나 Tab, Home·End로 이동합니다. Enter·Space로 선택하고 Shift+F10 또는 메뉴 키로 우클릭 메뉴를 엽니다. Esc로 복귀합니다.
- 주 화면에 전체화면 앱이 떠 있을 때는 두 바가 숨겨집니다. 시작 메뉴를 열거나 Ctrl+Alt+D로 Dock을 불러올 수 있습니다.
- Dock의 빈 공간을 우클릭해서 Windows 작업 표시줄 숨김을 켜면 시작 메뉴를 열어도 기본 작업 표시줄은 숨겨집니다. Explorer가 주 화면이나 보조 화면의 작업 표시줄을 다시 표시하는 이벤트를 감지해 처리합니다. OrbitBar를 종료하거나 숨김을 끄면 이전 설정을 복원합니다.

## 작업 관리자

상단바 왼쪽 원에서 **작업 관리자**를 선택하면 별도의 Rust 프로세스가 열립니다. 다시 선택하면 열린 창을 앞으로 가져옵니다. 최소화한 창을 Dock에서 복원하거나 `orbitbar.exe --task-manager`로 직접 실행할 수 있습니다. Windows의 기본 작업 관리자와 Ctrl+Shift+Esc는 그대로 사용할 수 있습니다.

- **프로세스와 세부 정보**에서 이름·PID·경로를 검색하고 열 제목을 눌러 정렬합니다. 행을 두 번 클릭하면 해당 창으로 전환합니다. 우클릭하면 파일 위치, 우선순위 변경, 작업 끝내기가 나옵니다. 메모리는 작업 집합, I/O는 프로세스의 전체 읽기·쓰기 속도, TCP는 연결된 소켓 수입니다.
- **성능**에서 CPU, 메모리, 물리 디스크 읽기·쓰기, 네트워크 송수신, GPU 사용량의 최근 60회 측정값을 봅니다. GPU는 가장 바쁜 엔진을 기준으로 표시합니다. 읽지 못한 값은 `—`로 표시합니다.
- **앱 기록**은 관리자를 실행한 동안 관측한 CPU 시간, 개별 프로세스의 최대 메모리와 입출력 누계입니다. 닫으면 기록이 사라집니다. **사용자**에서 세션을 두 번 클릭하면 해당 세션으로 목록을 좁힙니다.
- **시작 앱**은 Run 레지스트리 키와 시작프로그램 폴더에 등록된 항목을 표시합니다. 사용 여부는 **시작 앱 설정**에서 Windows 설정을 열어 변경합니다. **서비스**에서는 상태를 보고 권한이 있으면 확인 후 시작하거나 중지할 수 있습니다.
- Ctrl+F는 검색, Ctrl+N은 새 작업 실행, F5는 새로 고침, Delete는 선택한 작업 종료 확인, Esc는 입력 취소입니다. 우측 상단에서 갱신을 일시 정지하거나 갱신 주기 및 항상 위에 표시를 선택합니다.
- 종료와 우선순위 변경은 확인 후 같은 프로세스인지 생성 시각과 경로로 재검사합니다. 시스템 세션, 핵심 Windows 구성 요소와 OrbitBar는 보호합니다. 권한을 자동으로 높이지 않습니다. 프로세스 목록, 사용자 이름과 입력한 명령은 OrbitBar에서 파일에 저장하거나 전송하지 않습니다.

## Zebar에서 전환하기

기존 `Zebar Early Startup` 예약 작업과 `starter-local` 설정이 있는 환경에서만 `switch.ps1`을 사용합니다. 일반 실행에는 이 스크립트가 필요 없습니다.

- `.\switch.ps1`은 소스를 빌드해 `%LOCALAPPDATA%\Programs\OrbitBar\OrbitBar.exe`에 설치하고 로그인 시 `OrbitBar Startup` 작업이 실행되도록 전환합니다. 미리 빌드한 파일을 쓰려면 `-Binary .\target\release\orbitbar.exe`를 지정합니다.
- 전환 전에 오디오, 고정 앱, 기존 설정과 네트워크를 검사합니다. iCloud 계정이나 일정을 조회하지 않습니다. 전환 후 실행 상태 검사가 실패하면 Zebar를 다시 켭니다.
- `.\switch.ps1 -Restore`는 OrbitBar를 종료하고 기존 Zebar 로그인 작업과 실행 상태를 복구합니다.

## iCloud 캘린더 연결 (선택 사항)

계정을 연결하지 않아도 기본 달력과 공휴일을 볼 수 있습니다. iCloud 일정을 표시하려면 다음 명령으로 Windows 자격 증명 입력 창을 엽니다.

```powershell
.\target\release\orbitbar.exe --calendar-connect
```

Apple 계정 이메일과 앱 전용 암호는 이 창에서만 입력하세요. 인증에 성공하면 Windows 자격 증명 관리자에 저장됩니다. 소스, 설정 파일, 환경 변수, 명령줄에 API 키나 암호를 넣지 마세요. 빌드에 계정 정보가 필요하지 않습니다.

계정 연결이나 달력 조회 시 HTTPS로 iCloud CalDAV 서버에 읽기 요청을 보냅니다. 일정 본문은 메모리에서만 처리합니다. `--calendar-disconnect`는 확인 후 Windows에 저장된 자격 증명을 삭제합니다. 같은 항목을 공유하는 앱에도 영향을 줄 수 있습니다.

## 데이터와 외부 장치

- 설정과 이력은 `%LOCALAPPDATA%\OrbitBar`에 저장됩니다. 최초 실행 때 기존 고정 앱·아이콘·순서·트레이 설정·네트워크 기록을 복사합니다. WebView 저장소는 임시 복제본만 읽습니다. 양쪽 설정은 이후 독립적으로 관리합니다. 원복해도 Rust 설정을 삭제하지 않습니다.
- `status.json`은 현재 프로세스, 표시 여부, 작업 영역, 단축키, 센서 가용성, 트레이 수 등 진단값입니다. `backup\Zebar.xml`에 기존 예약 작업 원본이 있습니다.
- CPU·GPU 보조 온도는 기존 관리자 권한의 `Zebar Hardware Sensors` 작업이 LibreHardwareMonitor로 생성하는 `%USERPROFILE%\.glzr\zebar\starter-local\hardware.json`을 읽습니다. 이 별도 PowerShell 수집기와 드라이버는 유지해야 합니다. GPU 사용률과 VRAM은 NVIDIA의 nvidia-smi를 사용합니다.
- 로컬 설정, 네트워크 기록, 아이콘, 스크린샷에는 개인 정보가 포함될 수 있습니다. 이슈나 기여 코드에 첨부하기 전에 내용을 확인하세요. `review`, `release`, `.cargo` 폴더와 로컬 자격 증명 파일은 Git 추적에서 제외합니다.

## 화면과 검사

상단바는 높이 32 DIP에 검은색 배경(알파 237/255)과 Windows Blur를 사용합니다. 화면 배율 125%에서 높이는 40픽셀입니다. 가로 폭이 1280 DIP 이상이면 네트워크 아이콘 옆에 현재 핑을 표시합니다. 좁은 화면에서는 사용량 막대, 온도, 전송 속도를 순차적으로 생략합니다. Dock은 화면 뒤쪽의 무늬까지 보이도록 Windows Acrylic을 끄고 픽셀별 투명도로 합성합니다. 중앙부는 기본 투명도 60%에 짙은 무채색을 입히고 가장자리에는 가는 윤곽선과 반사광을 그립니다. 아이콘과 실행 표시는 별도로 그립니다. Dock 우클릭 메뉴는 기존 밝은 반투명 배경과 진한 글자를 사용합니다.

Dock과 트레이 아이콘은 원본의 색상에 알파를 미리 곱한 뒤 Lanczos3 필터로 실제 표시 크기에 맞춰 그립니다. 마우스를 올려 확대하거나 모니터 배율이 바뀌면 원본에서 다시 계산하고, 아이콘마다 최대 16가지 크기를 메모리에 보관합니다. 기존 아이콘 파일은 그대로 유지합니다.

```powershell
cargo fmt --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
cargo test --locked --release manager_isolated_window -- --ignored
cargo test --locked --release task_manager_probe -- --ignored
cargo test --locked --release manager_preview -- --ignored
cargo test --locked --release dock_icon_preview -- --ignored --nocapture
cargo test --locked --release window_checks::private_desktop -- --ignored --nocapture
cargo test --locked --release window_checks::installed_ -- --ignored --nocapture --test-threads=1
cargo test --locked --release glass_tests -- --ignored --nocapture --test-threads=1
.\test-fullscreen.ps1
.\test-windows.ps1 -TopOnly -Snapshots
.\test-windows.ps1 -Pointer -Snapshots
```

`manager_isolated_window`는 별도 데스크톱에서 빌드한 작업 관리자 창과 Dock 등록, 입력 및 종료를 검사합니다. `task_manager_probe`는 실제 성능 카운터를 읽고 직접 만든 시험용 자식 프로세스에만 우선순위 변경과 종료를 요청합니다. `manager_preview`는 가상 데이터로 프로세스와 성능 화면을 `review`에 저장합니다.

`dock_icon_preview`는 로컬 고정 앱을 기본 크기와 확대 상태로 그려 `review/icons-normal.png`와 `review/icons-zoom.png`로 저장합니다. `private_desktop`은 사용자의 화면을 전환하지 않고 별도 Windows 데스크톱에서 창 복원과 작업 표시줄 모의 창의 표시 이벤트를 검사합니다.

설치본 검사는 실제 포인터와 포커스를 사용합니다. `installed_restore`는 시험 창의 미리보기를 확인하고 Dock 아이콘을 선택합니다. `installed_fullscreen_switch`는 투명한 전체화면 시험 창을 열고 Ctrl+Alt+D로 Dock을 호출한 뒤 별도 프로세스의 최소화된 시험 창을 선택합니다.

합성 검사는 시험 창과 설치된 Dock을 각각 검사합니다. 실행 중인 Dock을 포인터로 잠시 표시하고, 밝고 어두운 시험 배경의 줄무늬가 얼마나 보이는지 비교합니다. 결과는 `review/glass.png`와 `review/live-glass.png`로 저장합니다. 일반 실행 중에는 화면을 캡처하지 않습니다. 전체화면 검사는 투명한 테두리 없는 창으로 두 바의 숨김과 복귀를 확인합니다. 마우스 검사는 실제 포인터를 잠시 옮기고 단축키를 보낸 뒤 포인터를 원래 위치로 복원합니다. `-TopOnly -Snapshots`는 상단바만 캡처합니다. `-All`을 추가로 지정하면 달력을 열어 iCloud 응답을 기다리고 네트워크 기록을 읽음 처리합니다.

## 라이선스

OrbitBar 소스는 [MIT 라이선스](LICENSE)로 배포합니다. 포함된 외부 코드와 글꼴에는 각 라이선스가 적용됩니다.

- [Glzr Software의 systray-util](vendor/systray-util/LICENSE)에는 빌드 설정, 메시지 크기 검사, 전송 오류 처리와 트레이 좌표 수정을 적용했습니다.
- [Pretendard 글꼴](assets/Pretendard-LICENSE.txt)
- [점프 목록 구현](assets/JumpList-LICENSE.txt)
