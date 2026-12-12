/// Names indexed by the persisted annotation label. Zero clears the category.
pub const CATEGORY_NAMES: [&str; 11] = [
    "None", "Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Pink", "Teal", "Brown", "Gray",
];

pub const MAX_LABEL: i64 = (CATEGORY_NAMES.len() - 1) as i64;

pub fn category_name(label: i64) -> Option<&'static str> {
    CATEGORY_NAMES.get(usize::try_from(label).ok()?).copied()
}
