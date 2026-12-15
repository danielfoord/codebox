//! Codebox's application layer: the use cases, and the ports (traits) they need from the outside world. Depends
//! on the domain only; infrastructure implements the ports, and the app and the runner wire the two together.

pub mod output;
pub mod ports;
pub mod use_cases;
