//! The manual QA helper: walks a person through `qa/catalogue.md`, one workflow at a time.
//!
//! The server keeps no state. The page holds the progress (in session storage and in save files) and sends it with every
//! action; [`session`] applies it to the catalogue as it is on disk now. [`setup`] writes the Setup panel.
pub mod catalogue;
pub mod session;
pub mod setup;
pub mod web;
