//! Background services. Each owns its threads and reaches the desk only through `AppHandle::update`.

pub mod listen;
