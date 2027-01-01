//! 실행 파일에 아이콘을 넣는다. GPUI는 1번 리소스를 창과 작업 표시줄에 쓴다.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile()
        .expect("아이콘을 넣지 못했습니다");
}
