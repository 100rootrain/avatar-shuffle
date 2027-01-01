//! GitHub 프로필 사진을 주기마다 무작위로 바꾼다.
//! 앱은 사진을 Gravatar에 올리고, 바꾸는 일은 사용자의 Cloudflare 계정에 올린 Worker(worker/worker.mjs)가 한다.
pub mod api;
pub mod cloudflare;
pub mod gravatar;
pub mod photo;
pub mod schedule;
pub mod settings;
pub mod ui;
