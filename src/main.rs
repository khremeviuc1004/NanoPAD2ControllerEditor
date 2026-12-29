use std::sync::{Arc, Mutex};

mod domain;
mod midi;
mod protocol;
mod selector;
mod ui;

fn main() -> Result<(), xilem::winit::error::EventLoopError> {
    let state = Arc::new(Mutex::new(midi::DeviceState::new()));
    let cmd_tx = midi::spawn(state.clone());
    ui::run(state, cmd_tx)
}
