/// Editor font settings shared by NR windows. Size is in tenths of a point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorFont {
    pub family: String,
    pub size_tenths: i32,
    pub weight: i32,
    pub italic: bool,
}

impl Default for EditorFont {
    fn default() -> Self {
        Self { family: "Consolas".into(), size_tenths: 120, weight: 400, italic: false }
    }
}

impl EditorFont {
    pub fn is_valid(&self) -> bool {
        !self.family.is_empty() && !self.family.contains('\0') && self.family.encode_utf16().count() < 32
            && self.size_tenths > 0 && (0..=1000).contains(&self.weight)
    }
}
