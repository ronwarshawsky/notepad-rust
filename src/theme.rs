#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Light,
    Dark,
    Gray,
}

impl Theme {
    pub fn code(self) -> i64 {
        match self { Self::Light => 0, Self::Dark => 1, Self::Gray => 2 }
    }
    pub fn from_code(code: i64) -> Option<Self> {
        match code { 0 => Some(Self::Light), 1 => Some(Self::Dark), 2 => Some(Self::Gray), _ => None }
    }
}
