//! 24×24 icons as mini SVG paths (`shapes::svg_path`). Stroked unless noted.

pub const ANC: &str = "M12 3 L19 6 V11.5 C19 15.8 16.1 19.3 12 21 C7.9 19.3 5 15.8 5 11.5 V6 Z M9 12 H15";
pub const AMBIENT: &str = "M4 10 V14 M8 7 V17 M12 4 V20 M16 7 V17 M20 10 V14";
pub const ADAPTIVE: &str = "M12 3.5 C12.7 8.7 15.3 11.3 20.5 12 C15.3 12.7 12.7 15.3 12 20.5 C11.3 15.3 8.7 12.7 3.5 12 C8.7 11.3 11.3 8.7 12 3.5 Z";
pub const OFF: &str = "M12 4 V11 M7.1 7.2 C3.4 10.4 4.3 16.4 8.7 18.6 C13.2 20.8 18.5 17.9 19 12.9 C19.2 10.7 18.3 8.6 16.9 7.2";
pub const WARNING: &str = "M12 3.5 L21.5 20 H2.5 Z M12 9.5 V14 M12 17 V17.2";
pub const SOUND: &str = "M4 9.5 H7.5 L12.5 5.5 V18.5 L7.5 14.5 H4 Z M15.5 9 C17.2 10.7 17.2 13.3 15.5 15 M18.2 6.5 C21.5 9.8 21.5 14.2 18.2 17.5";
/// Tabs: a finger touching, two sliders.
pub const TOUCH: &str = "M9.5 13 V5 C9.5 4.2 10.2 3.5 11 3.5 C11.8 3.5 12.5 4.2 12.5 5 V11 L16.6 11.8 C17.9 12.1 18.7 13.3 18.5 14.6 L18 18.3 C17.8 19.9 16.4 21 14.8 21 H12.2 C11.1 21 10.1 20.5 9.5 19.6 L6.2 14.9 C5.7 14.2 5.9 13.3 6.6 12.8 C7.3 12.4 8.1 12.5 8.6 13.1 L9.5 14.2";
pub const SLIDERS: &str = "M4 8 H13 M17 8 H20 M15 5.5 V10.5 M4 16 H7 M11 16 H20 M9 13.5 V18.5";
/// Background sounds: a raining cloud, waves, a drop, and noise as even, rising and falling bars.
pub const RAIN: &str = "M7 14 C4.8 14 3.5 12.5 3.5 10.8 C3.5 9 4.9 7.7 6.7 7.6 C7.3 5.3 9.2 4 11.5 4 C14.3 4 16.4 5.9 16.8 8.3 C18.9 8.3 20.5 9.5 20.5 11.2 C20.5 12.9 19.2 14 17.3 14 Z M8.5 17 L7.5 20 M12.5 17 L11.5 20 M16.5 17 L15.5 20";
pub const OCEAN: &str = "M3 9 C5 6.5 7 6.5 9 9 C11 11.5 13 11.5 15 9 C17 6.5 19 6.5 21 9 M3 15 C5 12.5 7 12.5 9 15 C11 17.5 13 17.5 15 15 C17 12.5 19 12.5 21 15";
pub const STREAM: &str = "M12 3.5 C15.5 8 17.5 11 17.5 14 C17.5 17.3 15 20 12 20 C9 20 6.5 17.3 6.5 14 C6.5 11 8.5 8 12 3.5 Z";
pub const NOISE_EVEN: &str = "M5 7 V17 M9.7 7 V17 M14.3 7 V17 M19 7 V17";
pub const NOISE_HIGH: &str = "M5 15 V18 M9.7 12 V18 M14.3 9 V18 M19 6 V18";
pub const NOISE_LOW: &str = "M5 6 V18 M9.7 9 V18 M14.3 12 V18 M19 15 V18";
/// Filled: the charging bolt, over the battery.
pub const BOLT: &str = "M13.5 3 L6 13.5 H11 L10 21 L18 10.5 H12.5 Z";
/// The window's buttons.
pub const MINIMIZE: &str = "M5 12 H19";
pub const CLOSE: &str = "M6 6 L18 18 M18 6 L6 18";
