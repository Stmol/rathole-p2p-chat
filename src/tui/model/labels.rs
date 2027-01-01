//! Contact presentation uses terminal cells. A key fragment is only a
//! visual aid, never the identity used to route a message or approve access.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ratatui::{style::Style, text::Span};

use super::{AccountId, ContactView};

const COMPACT_WIDTH: usize = 15;
const MIN_SUFFIX: usize = 6;

impl ContactView {
    pub fn compact_label(&self) -> String {
        self.fitted_label(COMPACT_WIDTH)
    }

    pub(crate) fn fitted_label(&self, available: usize) -> String {
        let width = available.min(COMPACT_WIDTH);
        let Some(suffix) = &self.key_suffix else {
            return fit_label(self.label(), width);
        };
        let room = width.saturating_sub(suffix.len() + 2);
        if room == 0 {
            // The first character of a minimal suffix distinguishes keys
            // sharing the rest. A lone ellipsis would hide that difference.
            if width == 1 {
                return suffix[..1].to_owned();
            }
            return fit_label(suffix, width);
        }
        format!("{} ·{suffix}", fit_label(self.label(), room))
    }

    pub(crate) fn shows_key_suffix(&self) -> bool {
        self.key_suffix.is_some()
    }

    /// A signed name may itself look like another row's generated label.
    /// Include those collisions transitively. Every row receives at most
    /// one suffix, chosen to distinguish it across the whole contact list.
    pub(in crate::tui) fn distinguish(rows: &mut [Self]) {
        let mut names = BTreeMap::<String, Vec<usize>>::new();
        for (index, row) in rows.iter_mut().enumerate() {
            row.key_suffix = None;
            if row.account_id.is_some() {
                names
                    .entry(row.compact_label().trim().to_owned())
                    .or_default()
                    .push(index);
            }
        }
        let mut pending: Vec<_> = names
            .values()
            .filter(|group| group.len() > 1)
            .flatten()
            .copied()
            .collect();
        if pending.is_empty() {
            return;
        }
        let mut suffixes = key_suffixes(rows.iter().filter_map(|row| row.account_id));
        while let Some(index) = pending.pop() {
            let row = &mut rows[index];
            if row.key_suffix.is_some() {
                continue;
            }
            let account = row.account_id.expect("account group");
            row.key_suffix = Some(suffixes.remove(&account).expect("one row per account"));
            if let Some(matches) = names.remove(row.compact_label().trim()) {
                pending.extend(matches);
            }
        }
    }
}

/// Use the shortest common suffix length that distinguishes all accounts.
pub(in crate::tui) fn key_suffixes(
    accounts: impl Iterator<Item = AccountId>,
) -> HashMap<AccountId, String> {
    let keys: Vec<_> = accounts.map(|account| (account, account.npub())).collect();
    let start = (0..=AccountId::NPUB_LEN - MIN_SUFFIX)
        .rev()
        .find(|&start| {
            let mut seen = BTreeSet::new();
            keys.iter().all(|(_, key)| seen.insert(&key[start..]))
        })
        .expect("one row per account");
    keys.into_iter()
        .map(|(account, key)| (account, key[start..].to_owned()))
        .collect()
}

/// Keep both ends of a key or name intact at grapheme boundaries.
fn fit_label(value: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let span = Span::raw(value);
    let glyphs: Vec<_> = span
        .styled_graphemes(Style::new())
        .filter_map(|glyph| {
            let cells = Span::raw(glyph.symbol).width();
            (cells > 0).then_some((glyph.symbol, cells))
        })
        .collect();
    if glyphs.iter().map(|(_, cells)| cells).sum::<usize>() <= width {
        return glyphs.iter().map(|(text, _)| *text).collect();
    }
    let mut label = String::new();
    let mut head = (width - 1).div_ceil(2);
    for &(text, cells) in &glyphs {
        if cells > head {
            break;
        }
        label.push_str(text);
        head -= cells;
    }
    label.push('…');
    let mut tail = (width - 1) / 2 + head;
    let mut end = glyphs.len();
    for &(_, cells) in glyphs.iter().rev() {
        if cells > tail {
            break;
        }
        tail -= cells;
        end -= 1;
    }
    label.extend(glyphs[end..].iter().map(|(text, _)| *text));
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_titles_keep_the_difference_before_a_long_shared_key_ending() {
        let mut first = crate::tui::tests::verified_contact(1);
        let mut second = crate::tui::tests::verified_contact(2);
        first.key_suffix = Some("q23456789acdefgh".into());
        second.key_suffix = Some("p23456789acdefgh".into());
        for width in 1..=COMPACT_WIDTH {
            let left = first.fitted_label(width);
            let right = second.fitted_label(width);
            assert_ne!(left, right);
            assert!(Span::raw(left).width() <= width && Span::raw(right).width() <= width);
        }
    }

    #[test]
    fn fit_label_uses_available_width() {
        let value = crate::tui::tests::ENDPOINT;
        assert_eq!(fit_label(value, value.chars().count()), value);
        let fitted = fit_label(value, 31);
        assert_eq!(fitted.chars().count(), 31);
        assert!(fitted.contains('…'));
        assert!(fitted.starts_with("890456a6bd153"));
        assert!(fitted.ends_with("f06cec88"));
        assert_eq!(fit_label("e\u{301}雪友達", 4), "e\u{301}…達");
    }
}
