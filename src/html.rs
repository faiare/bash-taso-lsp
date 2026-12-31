//! 信用できない HTML から、読むのに要る所だけを取り出す。
//!
//! 残すのは、段落・改行・箇条書き・太字・整形済みの文だけ。リンクや画像は、文だけにする。

use crate::describe::fenced;

/// `markdown` でなければ、飾らない文字列。
#[must_use]
pub fn render(html: &str, markdown: bool) -> String {
    let mut writer = Writer {
        markdown,
        ..Writer::default()
    };
    // 整形済みの文の中なら、集めたもの。
    let mut verbatim: Option<String> = None;
    let mut rest = html;
    while !rest.is_empty() {
        let (text, after) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
        let (tag, after) = match read_tag(after) {
            Read::Tag(tag, after) => (Some(tag), after),
            Read::Text(after) => (None, after),
        };
        // タグでない `<` は、文のうち。
        let literal = if tag.is_none() && text.len() < rest.len() {
            "<"
        } else {
            ""
        };
        rest = after;
        match &mut verbatim {
            Some(verbatim) => {
                decode(text, |character| verbatim.push(character));
                verbatim.push_str(literal);
            }
            None => {
                decode(text, |character| writer.push(character));
                literal.chars().for_each(|character| writer.push(character));
            }
        }
        let Some(tag) = tag else {
            continue;
        };
        if tag.name == "pre" {
            if let Some(text) = verbatim.take() {
                writer.block(&text);
            }
            if !tag.closes {
                verbatim = Some(String::new());
            }
        } else if let Some(verbatim) = &mut verbatim {
            if tag.name == "br" {
                verbatim.push('\n');
            }
        } else {
            writer.tag(&tag);
        }
        if !tag.closes && ["script", "style"].contains(&&*tag.name) {
            rest = after_element(rest, &tag.name);
        }
    }
    if let Some(text) = verbatim {
        writer.block(&text);
    }
    writer.finish()
}

struct Tag {
    name: String,
    closes: bool,
}

enum Read<'a> {
    Tag(Tag, &'a str),
    /// `<` か、何もない。
    Text(&'a str),
}

/// `text` は、`<` で始まるか空。閉じていないタグは、終わりまで続くとみなす。
fn read_tag(text: &str) -> Read<'_> {
    let Some(inner) = text.strip_prefix('<') else {
        return Read::Text(text);
    };
    let nameless = |rest| {
        let tag = Tag {
            name: String::new(),
            closes: false,
        };
        Read::Tag(tag, rest)
    };
    if let Some(comment) = inner.strip_prefix("!--") {
        return nameless(comment.split_once("-->").map_or("", |(_, rest)| rest));
    }
    if inner.starts_with(['!', '?']) {
        return nameless(inner.split_once('>').map_or("", |(_, rest)| rest));
    }
    let (closes, inner) = match inner.strip_prefix('/') {
        Some(inner) => (true, inner),
        None => (false, inner),
    };
    if !inner.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return Read::Text(&text[1..]);
    }
    let is_end = |character: char| character.is_whitespace() || "/>".contains(character);
    let name = &inner[..inner.find(is_end).unwrap_or(inner.len())];
    // 属性の値の中の `>` では終わらない。
    let mut quote = None;
    let end = inner.find(|character| {
        match quote {
            Some(mark) if mark == character => quote = None,
            Some(_) => {}
            None if character == '>' => return true,
            None if "\"'".contains(character) => quote = Some(character),
            None => {}
        }
        false
    });
    let tag = Tag {
        name: name.to_ascii_lowercase(),
        closes,
    };
    Read::Tag(tag, end.map_or("", |end| &inner[end + 1..]))
}

/// 中身を読まない要素 `name` の、閉じるタグの後ろ。
fn after_element<'a>(text: &'a str, name: &str) -> &'a str {
    let ends = text.match_indices("</").map(|(at, _)| &text[at + 2..]);
    let mut ends = ends.filter(|end| {
        let found = end.get(..name.len());
        found.is_some_and(|found| found.eq_ignore_ascii_case(name))
    });
    let end = ends.next().and_then(|end| end.split_once('>'));
    end.map_or("", |(_, rest)| rest)
}

/// 文字参照を読み替えて、1 文字ずつ渡す。
fn decode(text: &str, mut push: impl FnMut(char)) {
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if first == '&'
            && let Some((character, after)) = reference(&rest[1..])
        {
            push(character);
            rest = after;
        } else {
            push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
}

/// `&` の後ろの文字参照と、その後。
fn reference(text: &str) -> Option<(char, &str)> {
    // 長く探さないよう、名前の長さを限る。
    let end = text.bytes().take(10).position(|byte| byte == b';')?;
    let name = &text[..end];
    let character = if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(number) => u32::from_str_radix(number, 16),
            None => number.parse(),
        };
        char::from_u32(code.ok()?).unwrap_or(char::REPLACEMENT_CHARACTER)
    } else {
        match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => ' ',
            "ndash" => '–',
            "mdash" => '—',
            "minus" => '−',
            "hellip" => '…',
            "lsquo" => '‘',
            "rsquo" => '’',
            "ldquo" => '“',
            "rdquo" => '”',
            "bull" => '•',
            "middot" => '·',
            "copy" => '©',
            _ => return None,
        }
    };
    Some((character, &text[end + 1..]))
}

/// 次の文字の前に入れる空き。
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    #[default]
    None,
    Space,
    Line,
    Paragraph,
}

#[derive(Default)]
struct Writer {
    markdown: bool,
    written: String,
    gap: Gap,
    /// 次の文字の前に、箇条書きの印を付ける。
    is_item: bool,
    /// 開いている太字の数。
    bold: usize,
    /// 太字の印を書いたまま、閉じていない。
    is_bold: bool,
    /// いまの行に書いた文字が、数字だけか、何もない。
    line: Line,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Line {
    #[default]
    Empty,
    Digits,
    Text,
}

impl Writer {
    fn wants(&mut self, gap: Gap) {
        self.gap = self.gap.max(gap);
    }

    fn tag(&mut self, tag: &Tag) {
        match &*tag.name {
            "br" => self.wants(Gap::Line),
            "b" | "strong" => {
                self.bold = if tag.closes {
                    self.bold.saturating_sub(1)
                } else {
                    self.bold + 1
                }
            }
            "li" => {
                self.wants(Gap::Paragraph);
                self.is_item = !tag.closes;
            }
            "address" | "article" | "blockquote" | "dd" | "div" | "dl" | "dt" | "h1" | "h2"
            | "h3" | "h4" | "h5" | "h6" | "hr" | "ol" | "p" | "section" | "table" | "tr" | "ul" => {
                self.wants(Gap::Paragraph);
            }
            "td" | "th" => self.wants(Gap::Space),
            _ => {}
        }
    }

    fn push(&mut self, character: char) {
        if character.is_whitespace() {
            return self.wants(Gap::Space);
        }
        if character.is_control() {
            return;
        }
        let wants_bold = self.markdown && self.bold > 0;
        // 太字は、段落をまたげない。
        if self.is_bold && (!wants_bold || self.gap > Gap::Space) {
            self.written.push_str("**");
            self.is_bold = false;
        }
        self.separate();
        if wants_bold && !self.is_bold {
            self.written.push_str("**");
            self.is_bold = true;
        }
        if self.markdown && self.is_special(character) {
            self.written.push('\\');
        }
        self.written.push(character);
        self.line = match self.line {
            Line::Empty | Line::Digits if character.is_ascii_digit() => Line::Digits,
            _ => Line::Text,
        };
    }

    /// Markdown の印として読まれる文字か。
    fn is_special(&self, character: char) -> bool {
        match character {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '&' => true,
            '-' | '+' | '=' => self.line == Line::Empty,
            '.' | ')' => self.line == Line::Digits,
            _ => false,
        }
    }

    fn separate(&mut self) {
        let gap = std::mem::take(&mut self.gap);
        if !self.written.is_empty() {
            self.written.push_str(match gap {
                Gap::None => "",
                Gap::Space => " ",
                Gap::Line if self.markdown => "  \n",
                Gap::Line => "\n",
                Gap::Paragraph => "\n\n",
            });
            match gap {
                Gap::None => {}
                Gap::Space => self.line = Line::Text,
                Gap::Line | Gap::Paragraph => self.line = Line::Empty,
            }
        }
        if std::mem::take(&mut self.is_item) {
            self.written.push_str("- ");
            self.line = Line::Empty;
        }
    }

    /// 整形済みの文。
    fn block(&mut self, text: &str) {
        let is_shown = |character: &char| *character == '\n' || !character.is_control();
        let text = text.replace("\r\n", "\n").replace('\t', "    ");
        let text: String = text.chars().filter(is_shown).collect();
        let text = text.trim_matches('\n').trim_end();
        if text.is_empty() {
            return;
        }
        if std::mem::take(&mut self.is_bold) {
            self.written.push_str("**");
        }
        self.wants(Gap::Paragraph);
        // 箇条書きの中には入れない。字下げが要る。
        self.is_item = false;
        self.separate();
        if self.markdown {
            self.written.push_str(&fenced("", text));
        } else {
            self.written.push_str(text);
        }
        self.wants(Gap::Paragraph);
    }

    fn finish(mut self) -> String {
        if self.is_bold {
            self.written.push_str("**");
        }
        self.written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needed_parts_become_markdown() {
        for (html, expected) in [
            (
                "<b>-l</b> use a long listing format",
                "**\\-l** use a long listing format",
            ),
            ("<p>a\n  b</p>\n<p>c<br/>d</p>", "a b\n\nc  \nd"),
            ("<B> a </B>b<b></b>c", "**a** bc"),
            ("<b>a<p>b</b></p>c", "**a**\n\n**b**\n\nc"),
            (
                "<ul><li><p>a</p></li><li>1. b</li><li></li></ul>c",
                "- a\n\n- 1\\. b\n\nc",
            ),
            (
                "x<pre>\n a\n<b>b</b> &lt;\n</pre>y",
                "x\n\n```\n a\nb <\n```\n\ny",
            ),
            ("<pre>```", "````\n```\n````"),
            (
                "a < b &amp;&amp; c &#x41;&#66;&unknown; &",
                "a \\< b \\&\\& c AB\\&unknown; \\&",
            ),
            ("", ""),
            (" <p> </p> ", ""),
        ] {
            assert_eq!(render(html, true), expected, "{html}");
        }
        assert_eq!(
            render("<b>-l</b> a_b<br>&lt;c<li>d", false),
            "-l a_b\n<c\n\n- d"
        );
    }

    #[test]
    fn nothing_active_is_left() {
        for (html, expected) in [
            ("a<script>alert('<b>')</SCRIPT >b", "ab"),
            ("a<style>x", "a"),
            ("a<!-- <b> -->b<!doctype html>c<!--", "abc"),
            (
                "<a href='command:x' title=\">\">text</a><img src=x onerror=y>",
                "text",
            ),
            ("[x](command:y)", "\\[x\\](command:y)"),
            ("&lt;img src=x&gt;", "\\<img src=x\\>"),
            ("a<b", "a"),
            ("a\u{1b}&#27;&#0;&#xD800;b", "a\u{fffd}b"),
        ] {
            assert_eq!(render(html, true), expected, "{html}");
        }
    }

    #[test]
    fn large_input_takes_linear_time() {
        let started = std::time::Instant::now();
        for part in [
            "<",
            "<b>",
            "</",
            "<!--",
            "&",
            "<script></",
            "<a '",
            "<pre>",
            "<li>",
        ] {
            let rendered = render(&part.repeat(200_000), true);
            assert!(rendered.len() < 4 << 20);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }
}
