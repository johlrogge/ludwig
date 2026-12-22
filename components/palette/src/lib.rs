//! The colors that tell repos apart on the page, and which repo gets which. A color is a
//! name; the page decides what it looks like in each theme.

use serde::{Deserialize, Serialize};

/// A color of the palette, as `repos.json` and the page name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Red,
    Blue,
    Green,
    Orange,
    Violet,
    Teal,
    Pink,
    Olive,
    Sky,
    Amber,
}

/// In the order they are given out: each far from the one before it.
pub const PALETTE: [Color; 10] = [
    Color::Red,
    Color::Blue,
    Color::Green,
    Color::Orange,
    Color::Violet,
    Color::Teal,
    Color::Pink,
    Color::Olive,
    Color::Sky,
    Color::Amber,
];

/// A color for each repo of a list, from what each wishes for, in the list's order. A wish
/// is granted unless one earlier in the list wished for the same color. The others get the
/// color that is used least so far, never that of a neighbour in the list, the first of the
/// palette if more are as good: no two get the same color until all are used.
pub fn assign(wishes: &[Option<Color>]) -> Vec<Color> {
    let mut colors: Vec<Option<Color>> = Vec::with_capacity(wishes.len());
    for wish in wishes {
        let granted = wish.filter(|wish| !colors.contains(&Some(*wish)));
        colors.push(granted);
    }
    for at in 0..colors.len() {
        if colors[at].is_some() {
            continue;
        }
        let neighbours = [at.checked_sub(1), Some(at + 1)];
        let neighbours: Vec<_> = neighbours
            .into_iter()
            .flatten()
            .filter_map(|n| colors.get(n).copied().flatten())
            .collect();
        let uses = |color: &Color| colors.iter().filter(|c| **c == Some(*color)).count();
        let free = PALETTE.iter().filter(|color| !neighbours.contains(color));
        colors[at] = free.min_by_key(|color| uses(color)).copied();
    }
    colors.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Color::*;
    use std::collections::BTreeSet;

    #[test]
    fn without_wishes_each_repo_gets_its_own_in_the_palettes_order() {
        let colors = assign(&[None; 10]);
        assert_eq!(colors, PALETTE);
        assert_eq!(colors.iter().collect::<BTreeSet<_>>().len(), 10);
    }

    #[test]
    fn a_wish_is_granted_and_the_others_take_what_is_left() {
        assert_eq!(
            assign(&[None, Some(Red), None, Some(Teal)]),
            [Blue, Red, Green, Teal]
        );
    }

    #[test]
    fn the_first_to_wish_for_a_color_gets_it() {
        assert_eq!(
            assign(&[None, Some(Pink), Some(Pink), Some(Red)]),
            [Blue, Pink, Green, Red]
        );
    }

    #[test]
    fn past_the_palette_colors_repeat_but_never_for_neighbours() {
        let colors = assign(&[None; 25]);
        assert_eq!(colors.len(), 25);
        assert_eq!(colors[..10], PALETTE);
        for pair in colors.windows(2) {
            assert_ne!(pair[0], pair[1], "{colors:?}");
        }
        for color in PALETTE {
            let uses = colors.iter().filter(|c| **c == color).count();
            assert!((2..=3).contains(&uses), "{color:?}: {colors:?}");
        }

        let mut wishes = [None; 11];
        wishes[10] = Some(Red);
        wishes[0] = Some(Amber);
        let colors = assign(&wishes);
        assert_eq!(colors[10], Red);
        assert_ne!(colors[9], Red, "{colors:?}");
        assert_eq!(colors.iter().collect::<BTreeSet<_>>().len(), 10);
    }

    #[test]
    fn a_color_is_its_lowercase_name_and_nothing_else_is_one() {
        let json = serde_json::to_string(&PALETTE).unwrap();
        assert_eq!(
            json,
            r#"["red","blue","green","orange","violet","teal","pink","olive","sky","amber"]"#
        );
        assert!(serde_json::from_str::<Color>(r#""teal""#).is_ok());
        for bad in [r#""Teal""#, r#""mauve""#, r##""#ff0000""##, r#""neutral""#] {
            assert!(serde_json::from_str::<Color>(bad).is_err(), "{bad}");
        }
    }
}
