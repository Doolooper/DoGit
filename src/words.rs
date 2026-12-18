//! The words that changed inside the lines of a diff: which removed line an
//! added one replaces, and where the two differ. UI-free.

use std::collections::HashMap;
use std::ops::Range;

use gix::diff::blob::{Algorithm, Diff, InternedInput};

use crate::diff::{DiffLine, LineKind};

/// Where the changed words of a line are, in bytes of its text.
pub type Places = Vec<Range<usize>>;

/// Lines with less than this in common (0 to 1) are two lines, not one that
/// changed: nearly all of both would be marked.
const LIKE: f32 = 0.5;
/// How many words may be compared to find which lines of a block go together.
/// In a larger one they go by their order, if there are as many of both.
const MAX_WORK: usize = 2_000_000;

/// The changed words of each line that has some, by its index in `lines`.
pub fn changed(lines: &[DiffLine]) -> HashMap<usize, Places> {
    let mut places = HashMap::new();
    let run = |from: usize, kind| from + lines[from..].iter().take_while(|line| line.kind == kind).count();
    let mut at = 0;
    while at < lines.len() {
        let middle = run(at, LineKind::Removed);
        let end = run(middle, LineKind::Added);
        for (old, new) in pairs(&lines[at..middle], &lines[middle..end]) {
            let (old, new) = (at + old, middle + new);
            let (gone, come) = differences(&lines[old].text, &lines[new].text);
            places.extend([(old, gone), (new, come)].into_iter().filter(|(_, places)| !places.is_empty()));
        }
        at = end.max(at + 1);
    }
    places
}

/// Which removed line became which added line, in their order.
fn pairs(old: &[DiffLine], new: &[DiffLine]) -> Vec<(usize, usize)> {
    if old.is_empty() || new.is_empty() {
        return Vec::new();
    }
    let (a, b) = (bags(old), bags(new));
    let words = |bags: &[Bag]| bags.iter().map(|bag| bag.words.len() + 1).sum::<usize>();
    if words(&a).saturating_mul(b.len()).saturating_add(words(&b).saturating_mul(a.len())) > MAX_WORK {
        let as_many = a.len() == b.len();
        return (0..a.len()).filter(|&i| as_many && a[i].like(&b[i]) >= LIKE).map(|i| (i, i)).collect();
    }
    // The pairs with the most in common together, none crossing another:
    // `best` is how much the lines from `i` and from `j` on can have.
    let wide = b.len() + 1;
    let mut like = vec![0.0f32; a.len() * wide];
    let mut best = vec![0.0f32; (a.len() + 1) * wide];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let same = a[i].like(&b[j]);
            let pair = if same >= LIKE { same + best[(i + 1) * wide + j + 1] } else { 0.0 };
            like[i * wide + j] = same;
            best[i * wide + j] = pair.max(best[(i + 1) * wide + j]).max(best[i * wide + j + 1]);
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        let (most, same) = (best[i * wide + j], like[i * wide + j]);
        if same >= LIKE && most == same + best[(i + 1) * wide + j + 1] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if most == best[(i + 1) * wide + j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn bags(lines: &[DiffLine]) -> Vec<Bag<'_>> {
    lines.iter().map(|line| Bag::new(&line.text)).collect()
}

/// The words of a line, sorted, without the space between them.
struct Bag<'a> {
    words: Vec<&'a str>,
    /// Their length together.
    len: usize,
}

impl<'a> Bag<'a> {
    fn new(text: &'a str) -> Self {
        let mut words: Vec<&str> = words(text).filter(|word| !is_space(word)).collect();
        words.sort_unstable();
        Self { len: words.iter().map(|word| word.len()).sum(), words }
    }

    /// How much of both lines is in the other too, from 0 to 1.
    fn like(&self, other: &Bag) -> f32 {
        let (mut i, mut j, mut same) = (0, 0, 0);
        while let (Some(a), Some(b)) = (self.words.get(i), other.words.get(j)) {
            match a.cmp(b) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    same += a.len();
                    (i, j) = (i + 1, j + 1);
                }
            }
        }
        if same == 0 { 0.0 } else { (2 * same) as f32 / (self.len + other.len) as f32 }
    }
}

/// What only `old` has, and what only `new` has.
fn differences(old: &str, new: &str) -> (Places, Places) {
    let mut input = InternedInput::default();
    input.update_before(words(old));
    input.update_after(words(new));
    let diff = Diff::compute(Algorithm::Myers, &input);
    (places(old, |word| diff.is_removed(word)), places(new, |word| diff.is_added(word)))
}

/// The places of the words `is_changed` picks by their number, as one where
/// only space is between them.
fn places(text: &str, is_changed: impl Fn(u32) -> bool) -> Places {
    let (mut places, mut at): (Places, usize) = (Vec::new(), 0);
    for (i, word) in words(text).enumerate() {
        let here = at..at + word.len();
        at = here.end;
        if is_changed(i as u32) {
            match places.last_mut() {
                Some(last) if is_space(&text[last.end..here.start]) => last.end = here.end,
                _ => places.push(here),
            }
        }
    }
    places
}

fn is_space(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

/// `text` in pieces: names and numbers, the space between, and every other
/// character by itself.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let kind = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let end = match kind(first) {
            2 => first.len_utf8(),
            same => rest.find(|c| kind(c) != same).unwrap_or(rest.len()),
        };
        let (word, after) = rest.split_at(end);
        rest = after;
        Some(word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::diff_file;

    /// The lines of the diff that have marks, with those in brackets.
    fn marked(old: &str, new: &str) -> Vec<String> {
        let diff = diff_file("a.txt", old.as_bytes(), new.as_bytes(), crate::diff::Options::default());
        let mut lines: Vec<_> = diff.words.iter().collect();
        lines.sort_by_key(|(line, _)| **line);
        let show = |(&line, places): (&usize, &Places)| {
            let line = &diff.lines[line];
            let mut text = line.text.clone();
            for place in places.iter().rev() {
                text.insert(place.end, ']');
                text.insert(place.start, '[');
            }
            format!("{}{text}", if line.kind == LineKind::Added { '+' } else { '-' })
        };
        lines.into_iter().map(show).collect()
    }

    #[test]
    fn marks_the_words_that_differ() {
        assert_eq!(marked("let a = max(b, 10);\n", "let a = min(b, 12);\n"), ["-let a = [max](b, [10]);", "+let a = [min](b, [12]);"]);
        // Only one side has more.
        assert_eq!(marked("call(one, two)\n", "call(one, two, six)\n"), ["+call(one, two[, six])"]);
        // Words beside each other are one place; names are whole.
        assert_eq!(marked("the old words stay here\n", "the new text stay here\n"), ["-the [old words] stay here", "+the [new text] stay here"]);
        assert_eq!(marked("read_größe(file, größe)\n", "read_größen(file, größe)\n"), ["-[read_größe](file, größe)", "+[read_größen](file, größe)"]);
        // Only the space at the start changed.
        assert_eq!(marked("  a = b;\n", "    a = b;\n"), ["-[  ]a = b;", "+[    ]a = b;"]);
    }

    #[test]
    fn leaves_lines_that_are_not_alike() {
        assert!(marked("return none;\n", "let total = add(x, y);\n").is_empty());
        assert!(marked("", "a new line\n").is_empty());
        assert!(marked("\nkeep\n", "x\nkeep\n").is_empty());
    }

    #[test]
    fn finds_the_line_it_became() {
        // Two lines were put before it, and one after it is gone.
        let old = "let width = 10;\nsomething else entirely\n";
        let new = "// about it\nstruct Other;\nlet width = 20;\n";
        assert_eq!(marked(old, new), ["-let width = [10];", "+let width = [20];"]);
        // Never to a line above one that is taken.
        let old = "a = first(1)\nb = second(1)\n";
        let new = "b = second(2)\na = first(2)\n";
        assert_eq!(marked(old, new).len(), 2);
    }

    #[test]
    fn a_large_block_goes_by_its_order() {
        let text = |n: usize, word: &str| (0..n).map(|i| format!("row {i} is {word}\n")).collect::<String>();
        assert_eq!(marked(&text(1_000, "old"), &text(1_000, "new")).len(), 2_000);
        assert!(marked(&text(1_000, "old"), &text(1_001, "new")).is_empty());
    }
}
