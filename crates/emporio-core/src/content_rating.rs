//! The age an appstream `<content_rating type="oars-1.x">` asks for.
//!
//! Each `<content_attribute id="violence-cartoon">mild</content_attribute>` maps to the age
//! Common Sense Media recommends for that content at that level (the table libappstream
//! applies); the app's age is the highest of them. Flathub shows the same number, never below
//! 3: a rated app with nothing to flag, and one that only flags the mildest content, are 3+.

use crate::AgeRating;

/// Ages for the levels `mild`, `moderate` and `intense` of each OARS content attribute;
/// `none` is always 0. Attributes not listed here (a newer OARS revision's) are ignored.
const CSM_AGES: &[(&str, [u32; 3])] = &[
    ("drugs-alcohol", [11, 13, 16]),
    ("drugs-narcotics", [12, 14, 17]),
    ("drugs-tobacco", [10, 13, 13]),
    ("language-discrimination", [9, 10, 11]),
    ("language-humor", [3, 8, 14]),
    ("language-profanity", [8, 11, 14]),
    ("money-advertising", [7, 8, 10]),
    ("money-gambling", [7, 10, 18]),
    ("money-purchasing", [12, 14, 15]),
    ("sex-adultery", [8, 10, 18]),
    ("sex-appearance", [10, 10, 15]),
    ("sex-homosexuality", [13, 14, 15]),
    ("sex-nudity", [12, 14, 14]),
    ("sex-prostitution", [12, 14, 18]),
    ("sex-themes", [13, 14, 15]),
    ("social-audio", [15, 15, 15]),
    ("social-chat", [4, 10, 13]),
    ("social-contacts", [12, 12, 12]),
    ("social-info", [0, 13, 13]),
    ("social-location", [13, 13, 13]),
    ("violence-bloodshed", [9, 11, 18]),
    ("violence-cartoon", [3, 4, 6]),
    ("violence-desecration", [13, 15, 18]),
    ("violence-fantasy", [3, 7, 8]),
    ("violence-realistic", [4, 9, 14]),
    ("violence-sexual", [18, 18, 18]),
    ("violence-slavery", [13, 15, 18]),
    ("violence-worship", [13, 15, 18]),
];

/// The lowest age Flathub reports for a rated app.
const FLOOR: u32 = 3;

/// The age rating of the `(attribute id, level)` pairs of one `<content_rating>`.
pub fn age_rating<'a>(attributes: impl IntoIterator<Item = (&'a str, &'a str)>) -> AgeRating {
    let mut minimum_age = FLOOR;
    let mut flags = 0;
    for (id, level) in attributes {
        let level = match level.trim() {
            "mild" => 0,
            "moderate" => 1,
            "intense" => 2,
            _ => continue,
        };
        if let Some((_, ages)) = CSM_AGES.iter().find(|(known, _)| *known == id) {
            flags += 1;
            minimum_age = minimum_age.max(ages[level]);
        }
    }
    AgeRating {
        minimum_age,
        label: None,
        flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(attributes: &[(&str, &str)]) -> (u32, usize) {
        let r = age_rating(attributes.iter().copied());
        (r.minimum_age, r.flags)
    }

    #[test]
    fn the_highest_attribute_decides_and_none_is_not_a_flag() {
        assert_eq!(rate(&[]), (3, 0));
        assert_eq!(
            rate(&[("violence-cartoon", "none"), ("social-chat", "none")]),
            (3, 0)
        );
        assert_eq!(rate(&[("social-info", "mild")]), (3, 1));
        assert_eq!(rate(&[("social-chat", "intense")]), (13, 1));
        assert_eq!(
            rate(&[
                ("violence-realistic", "intense"),
                ("violence-bloodshed", "moderate"),
                ("drugs-alcohol", "mild"),
                ("social-chat", "intense"),
                ("social-audio", "intense"),
            ]),
            (15, 5)
        );
        assert_eq!(
            rate(&[("violence-bloodshed", "intense"), ("social-chat", "mild")]),
            (18, 2)
        );
    }

    /// Ratings Flathub publishes for apps with these attributes.
    #[test]
    fn matches_flathubs_published_ages() {
        assert_eq!(
            rate(&[
                ("violence-fantasy", "moderate"),
                ("violence-bloodshed", "mild"),
                ("social-chat", "intense")
            ])
            .0,
            13
        );
        assert_eq!(rate(&[("sex-themes", "moderate")]).0, 14);
        assert_eq!(rate(&[("social-info", "moderate")]).0, 13);
        assert_eq!(
            rate(&[("social-info", "mild"), ("money-purchasing", "mild")]).0,
            12
        );
        assert_eq!(
            rate(&[
                ("violence-desecration", "moderate"),
                ("violence-bloodshed", "moderate"),
                ("violence-realistic", "moderate"),
                ("social-chat", "intense")
            ])
            .0,
            15
        );
        assert_eq!(rate(&[("violence-cartoon", "mild")]).0, 3);
        assert_eq!(
            rate(&[("violence-bloodshed", "mild"), ("language-humor", "mild")]).0,
            9
        );
    }

    #[test]
    fn unknown_attributes_and_levels_are_ignored() {
        assert_eq!(
            rate(&[("made-up", "intense"), ("social-chat", "extreme")]),
            (3, 0)
        );
    }
}
