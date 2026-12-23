//! The part of XML that the S3 API answers with: elements and text. No
//! document type, no entity but the five of XML, no comment, no processing
//! instruction but the declaration.

/// The deepest answer, a list, nests four elements.
const MAX_DEPTH: usize = 8;

/// The text is no answer of the S3 API, or it is cut off.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Malformed;

/// An element with what it holds. Attributes are skipped.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Element<'a> {
    pub(crate) name: &'a str,
    /// The text as it stands in the answer, with its entities.
    raw: &'a str,
    children: Vec<Self>,
}

impl<'a> Element<'a> {
    /// The elements with `name` directly in this one.
    pub(crate) fn all(&self, name: &str) -> impl Iterator<Item = &Self> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// The text of the only element with `name` directly in this one, or
    /// `None` without such an element.
    pub(crate) fn find(&self, name: &str) -> Result<Option<String>, Malformed> {
        let mut found = self.all(name);
        match (found.next(), found.next()) {
            (None, _) => Ok(None),
            (Some(only), None) => only.text().map(Some),
            (Some(_), Some(_)) => Err(Malformed),
        }
    }

    /// [`find`](Self::find) for an element that must be there.
    pub(crate) fn get(&self, name: &str) -> Result<String, Malformed> {
        self.find(name)?.ok_or(Malformed)
    }

    fn text(&self) -> Result<String, Malformed> {
        let mut pieces = self.raw.split('&');
        let mut text = pieces.next().unwrap_or_default().to_owned();
        for piece in pieces {
            let (entity, rest) = piece.split_once(';').ok_or(Malformed)?;
            text.push(match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => return Err(Malformed),
            });
            text.push_str(rest);
        }
        Ok(text)
    }
}

/// The root element of `answer`. The caller bounds its length.
pub(crate) fn parse(answer: &[u8]) -> Result<Element<'_>, Malformed> {
    let answer = std::str::from_utf8(answer).map_err(|_| Malformed)?;
    // A service may send spaces while it works, before or after the
    // declaration.
    let mut rest = answer.trim_start_matches('\u{feff}').trim_start();
    if let Some(declaration) = rest.strip_prefix("<?xml ") {
        rest = declaration.split_once("?>").ok_or(Malformed)?.1;
    }
    let mut open: Vec<Element<'_>> = Vec::new();
    loop {
        let (text, tail) = rest.split_once('<').ok_or(Malformed)?;
        let (tag, tail) = tail.split_once('>').ok_or(Malformed)?;
        rest = tail;
        if !text.trim_ascii().is_empty() {
            // Text stands alone in its element.
            let inner = open.last_mut().ok_or(Malformed)?;
            if !inner.children.is_empty() || !tag.starts_with('/') {
                return Err(Malformed);
            }
            inner.raw = text;
        }
        let ended = if let Some(name) = tag.strip_prefix('/') {
            let ended = open.pop().ok_or(Malformed)?;
            if ended.name != name.trim_ascii_end() {
                return Err(Malformed);
            }
            ended
        } else {
            let (tag, empty) = match tag.strip_suffix('/') {
                Some(tag) => (tag, true),
                None => (tag, false),
            };
            let element = Element {
                name: name_of(tag)?,
                ..Element::default()
            };
            if !empty {
                if open.len() >= MAX_DEPTH {
                    return Err(Malformed);
                }
                open.push(element);
                continue;
            }
            element
        };
        match open.last_mut() {
            Some(outer) => outer.children.push(ended),
            None if rest.trim_ascii().is_empty() => return Ok(ended),
            None => return Err(Malformed),
        }
    }
}

/// The name in a start tag. A comment, a document type and an instruction
/// have none, and neither has a tag that an attribute with `>` cut short.
fn name_of(tag: &str) -> Result<&str, Malformed> {
    let name = tag.split_ascii_whitespace().next().ok_or(Malformed)?;
    let whole = |quote| tag.matches(quote).count().is_multiple_of(2);
    let letters = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':');
    if tag.starts_with(name) && name.bytes().all(letters) && whole('"') && whole('\'') {
        Ok(name)
    } else {
        Err(Malformed)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const LIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n  \
        <List xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Name>a&amp;b</Name>\
        <Next/><Item><Key>1</Key><ETag>&#34;x&#34;</ETag><Owner><Id>o</Id></Owner></Item>\
        <Item><Key> &lt;2&gt;&quot;&apos; </Key></Item></List>\n";

    #[test]
    fn an_answer_reads_as_elements_and_text() {
        let list = parse(LIST.as_bytes()).unwrap();
        assert_eq!(list.name, "List");
        assert_eq!(list.get("Name").unwrap(), "a&b");
        assert_eq!(list.get("Next").unwrap(), "");
        assert_eq!(list.find("Other"), Ok(None));
        assert_eq!(list.get("Other"), Err(Malformed));
        assert_eq!(list.get("Item"), Err(Malformed), "two of them");
        let keys: Vec<_> = list.all("Item").map(|item| item.get("Key")).collect();
        assert_eq!(keys, [Ok("1".to_owned()), Ok(" <2>\"' ".to_owned())]);
        // An entity we do not know spoils only the text that holds it.
        let tag = list.all("Item").next().unwrap().get("ETag");
        assert_eq!(tag, Err(Malformed));
    }

    #[test]
    fn a_cut_or_wrong_answer_is_refused() {
        for end in 0..LIST.trim_end().len() {
            assert_eq!(parse(&LIST.as_bytes()[..end]), Err(Malformed), "{end}");
        }
        let deep = |depth| "<a>".repeat(depth) + &"</a>".repeat(depth);
        assert!(parse(deep(MAX_DEPTH).as_bytes()).is_ok());
        for wrong in [
            deep(MAX_DEPTH + 1).as_str(),
            "text",
            "<a></b>",
            "</a>",
            "<a></a><b></b>",
            "<a></a>text",
            "<a>text<b></b></a>",
            "<a><b></b>text</a>",
            "<a><!-- comment --></a>",
            "<a><![CDATA[text]]></a>",
            "<!DOCTYPE a [<!ENTITY b \"c\">]><a></a>",
            "<a b=\">\"></a>",
            "< a></a>",
            "<></>",
        ] {
            assert_eq!(parse(wrong.as_bytes()), Err(Malformed), "{wrong}");
        }
        assert_eq!(parse(b"<a>\xff</a>"), Err(Malformed));
    }

    proptest! {
        #[test]
        fn no_bytes_panic(
            bytes in proptest::collection::vec(any::<u8>(), 0..64),
            text in "[<>/&;?!\"a-c ]{0,64}",
        ) {
            for answer in [bytes.as_slice(), text.as_bytes()] {
                if let Ok(root) = parse(answer) {
                    let _ = root.find("a");
                }
            }
        }
    }
}
