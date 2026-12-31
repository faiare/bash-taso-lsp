//! 整形。shfmt の結果と文書を行ごとに比べ、違う行だけの編集にする。
//!
//! 改行コードの違いは、違いとしない。shfmt は `\n` だけを書くが、それで文書の改行を変えることはしない。

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::external::Tools;
use crate::external::shfmt::{Indent, Unformatted};
use crate::settings::Settings;
use crate::text::TextRange;

/// 行の数の積がこれまでなら、いちばん長い共通の並びを、表を作って探す。
const MAX_TABLE: usize = 1 << 18;

/// 1 度しか現れない行で分けることを、繰り返す回数の上限。
const MAX_DEPTH: usize = 16;

/// `range` を `text` に置き換えること。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: TextRange,
    pub text: String,
}

/// `source` を整形する編集。前から順に並び、重ならない。`file` は、ディスクの文書の絶対パス。
///
/// # Errors
///
/// 整形できないとき。
pub fn format(
    source: &str,
    file: Option<&Path>,
    indent: Indent,
    settings: &Settings,
    tools: &Tools,
    cancelled: &AtomicBool,
) -> Result<Vec<Edit>, Unformatted> {
    // shfmt は `\r\n` も受け取るが、版による扱いの違いに頼らない。
    let input = source.replace("\r\n", "\n");
    let shfmt = &tools.shfmt;
    let output = shfmt.run(&input, file, indent, &settings.shfmt, cancelled)?;
    difference(source, &output, cancelled).ok_or(Unformatted::Cancelled)
}

/// `before` の違う行だけを `after` のものにする編集。取り消されたら `None`。
#[must_use]
pub fn difference(before: &str, after: &str, cancelled: &AtomicBool) -> Option<Vec<Edit>> {
    let old: Vec<&str> = before.split_inclusive('\n').collect();
    let new: Vec<&str> = after.split_inclusive('\n').collect();
    let mut numbers = HashMap::new();
    let old_numbers = numbered(&old, &mut numbers);
    let new_numbers = numbered(&new, &mut numbers);
    let kept = align(&old_numbers, &new_numbers, cancelled)?;

    let windows = old.iter().filter(|line| line.ends_with("\r\n")).count();
    let ending = if windows * 2 > before.matches('\n').count() {
        "\r\n"
    } else {
        "\n"
    };
    let mut edits = Vec::new();
    let (mut old_at, mut new_at, mut offset) = (0, 0, 0);
    // 終わりにも、変わらない行があるものとする。
    for (old_kept, new_kept) in kept.into_iter().chain([(old.len(), new.len())]) {
        let removed: usize = old[old_at..old_kept].iter().map(|line| line.len()).sum();
        if old_at < old_kept || new_at < new_kept {
            let mut text = String::new();
            for line in &new[new_at..new_kept] {
                let (written, is_ended) = content(line);
                text.push_str(written);
                if is_ended {
                    text.push_str(ending);
                }
            }
            let range = TextRange::at(offset, removed);
            edits.push(Edit { range, text });
        }
        offset += removed + old.get(old_kept).map_or(0, |line| line.len());
        (old_at, new_at) = (old_kept + 1, new_kept + 1);
    }
    Some(edits)
}

/// 行の番号。改行コードのほかが同じ行には、同じ番号を付ける。
fn numbered<'a>(lines: &[&'a str], numbers: &mut HashMap<(&'a str, bool), usize>) -> Vec<usize> {
    let lines = lines.iter().map(|line| {
        let next = numbers.len();
        *numbers.entry(content(line)).or_insert(next)
    });
    lines.collect()
}

/// 改行を除いた行と、改行で終わるか。
fn content(line: &str) -> (&str, bool) {
    match line.strip_suffix('\n') {
        Some(line) => (line.strip_suffix('\r').unwrap_or(line), true),
        None => (line, false),
    }
}

/// `old` と `new` の、同じとする要素の番号の組。どちらの番号も、前から順に増える。
///
/// 長い並びでは、いちばん長い共通の並びとは限らない。代わりに、長さの 2 乗の時間をかけない。
fn align(old: &[usize], new: &[usize], cancelled: &AtomicBool) -> Option<Vec<(usize, usize)>> {
    let mut kept = Vec::new();
    let mut rest = vec![(0..old.len(), 0..new.len(), 0)];
    while let Some((mut olds, mut news, depth)) = rest.pop() {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        while !olds.is_empty() && !news.is_empty() && old[olds.start] == new[news.start] {
            kept.push((olds.start, news.start));
            olds.start += 1;
            news.start += 1;
        }
        while !olds.is_empty() && !news.is_empty() && old[olds.end - 1] == new[news.end - 1] {
            olds.end -= 1;
            news.end -= 1;
            kept.push((olds.end, news.end));
        }
        if olds.is_empty() || news.is_empty() {
            continue;
        }
        if olds.len().saturating_mul(news.len()) <= MAX_TABLE {
            let common = longest_common(&old[olds.clone()], &new[news.clone()]);
            let common = common.into_iter();
            kept.extend(common.map(|(a, b)| (olds.start + a, news.start + b)));
            continue;
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let anchors = unique_common(old, &olds, new, &news);
        if anchors.is_empty() {
            continue;
        }
        let (mut old_from, mut new_from) = (olds.start, news.start);
        for (a, b) in anchors {
            kept.push((a, b));
            rest.push((old_from..a, new_from..b, depth + 1));
            (old_from, new_from) = (a + 1, b + 1);
        }
        rest.push((old_from..olds.end, new_from..news.end, depth + 1));
    }
    kept.sort_unstable();
    Some(kept)
}

/// いちばん長い共通の並び。
fn longest_common(old: &[usize], new: &[usize]) -> Vec<(usize, usize)> {
    // `lengths[a * width + b]` は、`old[a..]` と `new[b..]` の共通の長さ。
    let width = new.len() + 1;
    let mut lengths = vec![0_u32; (old.len() + 1) * width];
    for a in (0..old.len()).rev() {
        for b in (0..new.len()).rev() {
            let at = a * width + b;
            lengths[at] = if old[a] == new[b] {
                lengths[at + width + 1] + 1
            } else {
                lengths[at + width].max(lengths[at + 1])
            };
        }
    }
    let mut found = Vec::new();
    let (mut a, mut b) = (0, 0);
    while a < old.len() && b < new.len() {
        let at = a * width + b;
        if old[a] == new[b] {
            found.push((a, b));
            a += 1;
            b += 1;
        } else if lengths[at + width] >= lengths[at + 1] {
            a += 1;
        } else {
            b += 1;
        }
    }
    found
}

/// どちらの範囲にも 1 度だけ現れるものの、順の変わらない、いちばん長い並び。
fn unique_common(
    old: &[usize],
    olds: &Range<usize>,
    new: &[usize],
    news: &Range<usize>,
) -> Vec<(usize, usize)> {
    // 1 度だけ現れた場所。2 度目があれば `None`。
    let places = |lines: &[usize], range: &Range<usize>| {
        let mut places = HashMap::new();
        for at in range.clone() {
            let place = places.entry(lines[at]).or_insert(Some(at));
            if *place != Some(at) {
                *place = None;
            }
        }
        places
    };
    let (in_old, in_new) = (places(old, olds), places(new, news));
    let pairs = olds.clone().filter_map(|at| {
        in_old.get(&old[at]).copied().flatten()?;
        Some((at, in_new.get(&old[at]).copied().flatten()?))
    });
    let pairs: Vec<(usize, usize)> = pairs.collect();

    // `ends[n]` は、長さ n + 1 の増える並びのうち、終わりがいちばん小さいものの、終わりの組の番号。
    let mut ends: Vec<usize> = Vec::new();
    let mut previous = Vec::with_capacity(pairs.len());
    for (number, (_, place)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|end| pairs[*end].1 < *place);
        previous.push(length.checked_sub(1).map(|before| ends[before]));
        if length == ends.len() {
            ends.push(number);
        } else {
            ends[length] = number;
        }
    }
    let mut found = Vec::new();
    let mut last = ends.last().copied();
    while let Some(number) = last {
        found.push(pairs[number]);
        last = previous[number];
    }
    found.reverse();
    found
}
