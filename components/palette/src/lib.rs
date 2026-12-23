//! The colors that tell repos apart on the page, and which repo gets which. A color is a
//! name; the page decides what it looks like in each theme.

use std::collections::BTreeMap;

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

impl Color {
    /// As `repos.json` and the page name it.
    pub fn name(self) -> &'static str {
        match self {
            Color::Red => "red",
            Color::Blue => "blue",
            Color::Green => "green",
            Color::Orange => "orange",
            Color::Violet => "violet",
            Color::Teal => "teal",
            Color::Pink => "pink",
            Color::Olive => "olive",
            Color::Sky => "sky",
            Color::Amber => "amber",
        }
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Each far from the one before it, in the order the first free one is taken.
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

/// The color that each repo had when it was last given one, by name: kept across restarts,
/// so that a color, once given, stays.
pub type Remembered = BTreeMap<String, Color>;

/// Who got which color, and which wishes weren't granted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    /// One for each repo, in the list's order.
    pub colors: Vec<Color>,
    pub refused: Vec<Refused>,
    /// What to remember from now on.
    pub remembered: Remembered,
}

/// The repo at `repo` in the list wished for `color`, which the one at `holder` has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    pub repo: usize,
    pub color: Color,
    pub holder: usize,
}

/// A color for each repo of a list, from its name, what it wishes for and what it had, in
/// the list's order. A wish is granted unless one earlier in the list wished for the same
/// color. Then each of the others gets the color it had, as `remembered` says, if nobody has
/// that yet; then the color that its name gives it, if nobody has that yet. The rest get the
/// color used least so far, never that of a neighbour in the list, the first of the palette
/// if more are as good: no two get the same color until all are used. A repo that is added,
/// or a wish, so takes a color from at most the one repo that had it, and nobody else's
/// moves, now or at a later start.
///
/// What is given is remembered. A repo that is no longer listed keeps what it had, and gets
/// it back when it is listed again, unless another took it meanwhile: its color is free for
/// the others while it is away. With more repos than colors, what was had is neither used nor
/// remembered: colors are given as if for the first time, and may move when the list changes.
pub fn assign(repos: &[(&str, Option<Color>)], remembered: &Remembered) -> Given {
    let mut colors: Vec<Option<Color>> = vec![None; repos.len()];
    let mut refused = Vec::new();
    let fits = repos.len() <= PALETTE.len();
    let holder =
        |colors: &[Option<Color>], color: Color| colors.iter().position(|c| *c == Some(color));
    for (repo, (_, wish)) in repos.iter().enumerate() {
        let Some(color) = *wish else { continue };
        match holder(&colors, color) {
            Some(holder) => refused.push(Refused {
                repo,
                color,
                holder,
            }),
            None => colors[repo] = Some(color),
        }
    }
    let had = repos.iter().map(|(name, _)| remembered.get(*name).copied());
    let had: Vec<_> = had.map(|color| color.filter(|_| fits)).collect();
    let own = repos
        .iter()
        .map(|(name, _)| Some(own_color(name)))
        .collect();
    for tier in [had, own] {
        for (at, color) in tier.into_iter().enumerate() {
            let Some(color) = color else { continue };
            if colors[at].is_none() && holder(&colors, color).is_none() {
                colors[at] = Some(color);
            }
        }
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
    let colors: Vec<Color> = colors.into_iter().flatten().collect();
    let remembered = if fits {
        let mut kept = remembered.clone();
        kept.retain(|_, color| !colors.contains(color));
        let given = repos.iter().zip(&colors);
        kept.extend(given.map(|((name, _), color)| ((*name).to_owned(), *color)));
        kept
    } else {
        remembered.clone()
    };
    Given {
        colors,
        refused,
        remembered,
    }
}

/// The color that a name gives, the same each time: FNV-1a, fixed here, so that no
/// change of a library's hash moves it.
fn own_color(name: &str) -> Color {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    PALETTE[hash as usize % PALETTE.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use Color::*;
    use std::collections::BTreeSet;

    /// Without wishes.
    fn plain(names: &[&str]) -> Vec<Color> {
        let repos: Vec<_> = names.iter().map(|name| (*name, None)).collect();
        assign(&repos, &Remembered::new()).colors
    }

    /// Without wishes or memory.
    fn assign_new(repos: &[(&str, Option<Color>)]) -> Given {
        assign(repos, &Remembered::new())
    }

    /// Without wishes, after starts with each list of names in turn: who got what at the last.
    fn starts(lists: &[&[&str]]) -> (Vec<Color>, Remembered) {
        let mut remembered = Remembered::new();
        let mut colors = vec![];
        for names in lists {
            let repos: Vec<_> = names.iter().map(|name| (*name, None)).collect();
            let given = assign(&repos, &remembered);
            (colors, remembered) = (given.colors, given.remembered);
        }
        (colors, remembered)
    }

    fn unique(colors: &[Color]) -> bool {
        colors.iter().collect::<BTreeSet<_>>().len() == colors.len()
    }

    #[test]
    fn a_name_gives_its_color_and_those_that_collide_take_what_is_free() {
        assert_eq!(own_color("ludwig"), Amber);
        assert_eq!(own_color("beacon"), Amber);
        assert_eq!(
            plain(&["ludwig", "utsikt", "beacon"]),
            [Amber, Teal, Red],
            "beacon's own is ludwig's: it gets the first that is free"
        );
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let colors = plain(&names);
        assert!(unique(&colors), "{colors:?}");
    }

    #[test]
    fn a_wish_is_granted_and_takes_the_color_from_whoever_had_it_by_name() {
        let before = plain(&["ludwig", "utsikt", "mdma"]);
        assert_eq!(before, [Amber, Teal, Sky]);
        let given = assign_new(&[("ludwig", None), ("utsikt", Some(Sky)), ("mdma", None)]);
        assert_eq!(given.colors, [Amber, Sky, Red], "only mdma moves");
        assert_eq!(given.refused, []);
        let given = assign_new(&[("ludwig", None), ("utsikt", Some(Violet)), ("mdma", None)]);
        assert_eq!(given.colors, [Amber, Violet, Sky], "nobody else moves");
    }

    #[test]
    fn a_repo_added_anywhere_moves_at_most_the_one_it_collides_with() {
        let before = plain(&["ludwig", "utsikt", "mdma", "kiosk"]);
        assert_eq!(before, [Amber, Teal, Sky, Violet]);
        assert_eq!(
            plain(&["alpha", "ludwig", "utsikt", "mdma", "kiosk"]),
            [Olive, Amber, Teal, Sky, Violet],
            "a free color moves nobody"
        );
        assert_eq!(
            plain(&["delta", "ludwig", "utsikt", "mdma", "kiosk"]),
            [Teal, Amber, Red, Sky, Violet],
            "above utsikt with its color: only utsikt moves"
        );
    }

    #[test]
    fn a_repo_added_later_moves_nobody_even_when_its_color_is_taken() {
        let before: &[&str] = &["ludwig", "utsikt", "mdma", "kiosk"];
        assert_eq!(starts(&[before]).0, [Amber, Teal, Sky, Violet]);
        let (colors, remembered) = starts(&[
            before,
            &["delta", "ludwig", "utsikt", "mdma", "kiosk"],
            &["delta", "beacon", "ludwig", "utsikt", "mdma", "kiosk"],
        ]);
        assert_eq!(colors[2..], [Amber, Teal, Sky, Violet], "{colors:?}");
        assert!(unique(&colors), "{colors:?}");
        let again = starts(&[
            before,
            &["delta", "ludwig", "utsikt", "mdma", "kiosk"],
            &["delta", "beacon", "ludwig", "utsikt", "mdma", "kiosk"],
            &["delta", "beacon", "ludwig", "utsikt", "mdma", "kiosk"],
        ]);
        assert_eq!(again, (colors, remembered), "the next start moves nothing");
    }

    #[test]
    fn a_wish_still_wins_over_what_was_had_and_is_remembered() {
        let (_, remembered) = starts(&[&["ludwig", "utsikt", "mdma"]]);
        let given = assign(
            &[("ludwig", None), ("utsikt", Some(Sky)), ("mdma", None)],
            &remembered,
        );
        assert_eq!(given.colors[..2], [Amber, Sky]);
        assert_ne!(given.colors[2], Sky, "mdma moves");
        assert_eq!(given.remembered["utsikt"], Sky);
        let mdma = given.colors[2];
        let later = assign(
            &[("ludwig", None), ("utsikt", None), ("mdma", None)],
            &given.remembered,
        );
        assert_eq!(
            later.colors,
            [Amber, Sky, mdma],
            "the wish is gone, its color stays"
        );
    }

    #[test]
    fn a_repo_that_comes_back_gets_its_color_unless_another_took_it() {
        let full: &[&str] = &["ludwig", "utsikt", "mdma"];
        let (_, remembered) = starts(&[full, &["ludwig", "utsikt"]]);
        assert_eq!(remembered["mdma"], Sky, "kept while away");
        let (colors, _) = starts(&[
            full,
            &["ludwig", "utsikt"],
            &["ludwig", "u", "utsikt", "mdma"],
        ]);
        assert_eq!(colors[3], Sky, "back, before u whose own it is");
        assert_ne!(colors[1], Sky);

        let (colors, remembered) = starts(&[
            full,
            &["ludwig", "utsikt", "c"],
            &["ludwig", "utsikt", "c", "mdma"],
        ]);
        assert_eq!(
            colors[2], Sky,
            "c took it while mdma was away, and keeps it"
        );
        assert_ne!(colors[3], Sky);
        assert_eq!(remembered["mdma"], colors[3]);
    }

    #[test]
    fn past_the_palette_nothing_is_remembered() {
        let names: Vec<String> = (0..11).map(|n| format!("repo-{n}")).collect();
        let repos: Vec<_> = names.iter().map(|name| (name.as_str(), None)).collect();
        let remembered = Remembered::from([("repo-0".to_owned(), Pink)]);
        let given = assign(&repos, &remembered);
        assert_eq!(
            given.colors,
            assign_new(&repos).colors,
            "as if for the first time"
        );
        assert_eq!(given.remembered, remembered);
    }

    #[test]
    fn the_first_to_wish_for_a_color_gets_it_and_the_other_is_told() {
        let given = assign_new(&[("a", None), ("b", Some(Pink)), ("c", Some(Pink))]);
        assert_eq!(given.colors[1], Pink);
        assert_ne!(given.colors[2], Pink);
        assert!(unique(&given.colors), "{given:?}");
        assert_eq!(
            given.refused,
            [Refused {
                repo: 2,
                color: Pink,
                holder: 1
            }]
        );
    }

    #[test]
    fn past_the_palette_colors_repeat_but_never_for_neighbours() {
        let names: Vec<String> = (0..25).map(|n| format!("repo-{n}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let colors = plain(&names);
        assert_eq!(colors.len(), 25);
        assert!(unique(&colors[..10]), "{colors:?}");
        for pair in colors.windows(2) {
            assert_ne!(pair[0], pair[1], "{colors:?}");
        }
        for color in PALETTE {
            let uses = colors.iter().filter(|c| **c == color).count();
            assert!((2..=3).contains(&uses), "{color:?}: {colors:?}");
        }
    }

    #[test]
    fn a_color_is_its_lowercase_name_and_nothing_else_is_one() {
        for color in PALETTE {
            assert_eq!(
                serde_json::to_string(&color).unwrap(),
                format!("\"{color}\"")
            );
        }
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
