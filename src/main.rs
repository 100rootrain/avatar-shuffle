// 릴리스에서는 검은 콘솔 창이 같이 뜨지 않게 한다
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::sync::Arc;

use avatar_shuffle::api::{Api, Hosts};

fn main() {
    avatar_shuffle::ui::run(Arc::new(Api::new(Hosts::default())));
}
