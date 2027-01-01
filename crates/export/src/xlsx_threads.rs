//! XLSX threaded comments. Cell addresses belong to the root, never to a
//! second collection of replies that would need its own structural edits.
use super::comments::encoded;
use super::{CellRef, PackageWriter, Sheet};
use crate::ooxml_import::{self as xml, Namespace, Node, Relationship};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::io::{self, Write};
use syntra_doc_engine::calc::{CellComment, CommentMention, CommentMessage, CommentPerson};
use uuid::Uuid;

type People = BTreeMap<Uuid, CommentPerson>;
type Relations = BTreeMap<String, Relationship>;
const NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const REL: &str = "http://schemas.microsoft.com/office/2017/10/relationships";
pub(super) const PERSON_TYPE: &str = r#"<Override PartName="/xl/persons/person.xml" ContentType="application/vnd.ms-excel.person+xml"/>"#;
pub(super) const PERSON_LINK: &str = r#"<Relationship Id="rPeople" Type="http://schemas.microsoft.com/office/2017/10/relationships/person" Target="persons/person.xml"/>"#;

pub(super) fn content_type(n: usize) -> String {
    format!(
        r#"<Override PartName="/xl/threadedComments/comments{n}.xml" ContentType="application/vnd.ms-excel.threadedcomments+xml"/>"#
    )
}

pub(super) fn link(n: usize) -> String {
    format!(
        r#"<Relationship Id="rThreads" Type="{REL}/threadedComment" Target="../threadedComments/comments{n}.xml"/>"#
    )
}

fn related<'a>(links: &'a Relations, kind: &str) -> Result<Option<&'a str>, String> {
    let wanted = format!("{REL}/{kind}");
    let mut found = links.values().filter(|r| r.kind == wanted);
    match found.next() {
        None => Ok(None),
        Some(link) if !link.external && found.next().is_none() => Ok(Some(&link.target)),
        _ => Err(format!("Invalid {kind} relationship")),
    }
}

pub(super) fn guid(id: Uuid) -> String {
    id.braced().to_string().to_ascii_uppercase()
}

fn id(node: &Node, key: &str) -> Result<Uuid, String> {
    node.attr(key)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Invalid {key} on {}", node.name))
}

fn children<'a>(root: &'a Node, name: &'a str) -> impl Iterator<Item = &'a Node> {
    root.children
        .iter()
        .filter(move |n| n.namespace == Namespace::ThreadedComments && n.name == name)
}

pub(super) fn read_people(
    archive: &mut xml::Archive<'_>,
    links: &Relations,
) -> Result<People, String> {
    let mut people = People::new();
    if let Some(path) = related(links, "person")? {
        let root = xml::part(archive, path)?;
        if root.name != "personList" || root.namespace != Namespace::ThreadedComments {
            return Err(format!("{path}: invalid person list"));
        }
        for node in children(&root, "person") {
            let key = id(node, "id")?;
            let person = CommentPerson {
                display_name: node
                    .attr("displayName")
                    .ok_or("Missing displayName")?
                    .to_owned(),
                user_id: node.attr("userId").map(str::to_owned),
                provider_id: node.attr("providerId").map(str::to_owned),
            };
            if people.insert(key, person).is_some() {
                return Err(format!("{path}: duplicate person {key}"));
            }
        }
    }
    Ok(people)
}

#[derive(Default)]
pub(super) struct Registry {
    ids: HashSet<Uuid>,
    used: BTreeSet<Uuid>,
}

impl Registry {
    pub(super) fn has_threads(&self) -> bool {
        !self.used.is_empty()
    }

    fn person(&mut self, people: &People, id: Uuid) -> Result<(), String> {
        if !people.contains_key(&id) {
            return Err(format!("Unknown threaded comment person {id}"));
        }
        self.used.insert(id);
        Ok(())
    }

    pub(super) fn validate(
        &mut self,
        people: &People,
        messages: &[CommentMessage],
    ) -> Result<(), String> {
        if messages.is_empty() {
            return Err("Empty comment thread".into());
        }
        let mut local = HashSet::new();
        for (i, msg) in messages.iter().enumerate() {
            if !self.ids.insert(msg.id) {
                return Err(format!("Duplicate threaded comment {}", msg.id));
            }
            if !match msg.parent_id {
                None => i == 0,
                Some(parent) => local.contains(&parent),
            } {
                return Err(format!("Invalid parent for threaded comment {}", msg.id));
            }
            local.insert(msg.id);
            self.person(people, msg.person_id)?;
            if !msg.mentions.is_empty() {
                let len = msg.text.encode_utf16().count();
                for mention in &msg.mentions {
                    self.person(people, mention.person_id)?;
                    if !self.ids.insert(mention.id)
                        || mention.length == 0
                        || mention
                            .start
                            .checked_add(mention.length)
                            .is_none_or(|end| end as usize > len)
                    {
                        return Err(format!("Invalid mention {}", mention.id));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn write_people(&self, zip: &mut PackageWriter, people: &People) -> io::Result<()> {
        zip.start_file("xl/persons/person.xml")
            .map_err(io::Error::other)?;
        write!(zip, r#"<personList xmlns="{NS}">"#)?;
        for id in &self.used {
            let person = &people[id];
            write!(
                zip,
                r#"<person id="{}" displayName="{}""#,
                guid(*id),
                attribute(&person.display_name)?
            )?;
            for (key, value) in [
                ("userId", &person.user_id),
                ("providerId", &person.provider_id),
            ] {
                if let Some(value) = value {
                    write!(zip, r#" {key}="{}""#, attribute(value)?)?;
                }
            }
            write!(zip, "/>")?;
        }
        write!(zip, "</personList>")
    }
}

fn attribute(value: &str) -> io::Result<String> {
    Ok(encoded(value)?.replace('\n', "&#10;").replace('\t', "&#9;"))
}

fn message(node: &Node) -> Result<CommentMessage, String> {
    let mut mentions = Vec::new();
    for item in children(node, "mentions").flat_map(|list| children(list, "mention")) {
        let number = |key| {
            item.attr(key)
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| format!("Invalid mention {key}"))
        };
        mentions.push(CommentMention {
            id: id(item, "mentionId")?,
            person_id: id(item, "mentionpersonId")?,
            start: number("startIndex")?,
            length: number("length")?,
        });
    }
    Ok(CommentMessage {
        id: id(node, "id")?,
        person_id: id(node, "personId")?,
        parent_id: node
            .attr("parentId")
            .map(|_| id(node, "parentId"))
            .transpose()?,
        created: node
            .attr("dT")
            .map(|date| date.parse().map_err(|_| "Invalid threaded comment date"))
            .transpose()?,
        done: match node.attr("done") {
            None => None,
            Some("true" | "1") => Some(true),
            Some("false" | "0") => Some(false),
            _ => return Err("Invalid threaded comment resolution flag".into()),
        },
        text: children(node, "text")
            .next()
            .map(|text| text.text.clone())
            .unwrap_or_default(),
        mentions,
    })
}

pub(super) fn worksheet_part<'a>(
    archive: &mut xml::Archive<'_>,
    links: &'a Relations,
) -> Result<Option<(&'a str, Node)>, String> {
    related(links, "threadedComment")?
        .map(|path| xml::part(archive, path).map(|root| (path, root)))
        .transpose()
}

/// Resolve out-of-order replies without recursion. The heap preserves file
/// order when several parents are available. No graph is kept after import.
pub(super) fn read(
    root: &Node,
    sheet: &mut Sheet,
    people: &People,
    registry: &mut Registry,
    mut placeholders: HashMap<Uuid, CellRef>,
    remaining: &mut usize,
) -> Result<bool, String> {
    if root.name != "ThreadedComments" || root.namespace != Namespace::ThreadedComments {
        return Err("Invalid threaded comments root".into());
    }
    let mut pending = Vec::new();
    let mut replies = HashMap::<Uuid, Vec<usize>>::new();
    let mut ready = BinaryHeap::new();
    let mut ids = HashSet::new();
    for node in children(root, "threadedComment") {
        let msg = message(node)?;
        if !ids.insert(msg.id) {
            return Err(format!("Duplicate threaded comment {}", msg.id));
        }
        let address = node.attr("ref").map(super::comments::address).transpose()?;
        *remaining = remaining
            .checked_sub(
                std::mem::size_of::<CommentMessage>()
                    + msg.text.len()
                    + msg.mentions.len() * std::mem::size_of::<CommentMention>(),
            )
            .ok_or("Comment threads exceed workbook budget")?;
        if let Some(parent) = msg.parent_id {
            replies.entry(parent).or_default().push(pending.len());
        } else {
            ready.push(Reverse(pending.len()));
        }
        pending.push(Some((address, msg)));
    }
    let mut threads = Vec::<(CellRef, CellRef, Vec<CommentMessage>)>::new();
    let mut owners = HashMap::<Uuid, usize>::new();
    let mut relocated = false;
    while let Some(Reverse(index)) = ready.pop() {
        let (address, msg) = pending[index].take().expect("one parent per message");
        let owner = if let Some(parent) = msg.parent_id {
            let owner = owners[&parent];
            let (source, actual, _) = &threads[owner];
            if address.as_ref().is_some_and(|r| r != source && r != actual) {
                return Err(format!("Thread reply {} changes cell", msg.id));
            }
            owner
        } else {
            let legacy = placeholders.remove(&msg.id);
            let source = address
                .or_else(|| legacy.clone())
                .ok_or_else(|| format!("Missing cell for thread {}", msg.id))?;
            let actual = legacy.unwrap_or_else(|| source.clone());
            relocated |= source != actual;
            threads.push((source, actual, Vec::new()));
            threads.len() - 1
        };
        owners.insert(msg.id, owner);
        if let Some(children) = replies.remove(&msg.id) {
            ready.extend(children.into_iter().map(Reverse));
        }
        threads[owner].2.push(msg);
    }
    if threads.is_empty() || owners.len() != pending.len() {
        return Err("Empty, cyclic or orphaned comment thread".into());
    }
    if !placeholders.is_empty() {
        return Err("Unmatched threaded comment placeholder".into());
    }
    for (_, address, messages) in threads {
        if sheet
            .get_cell(address.row, address.col)
            .is_some_and(|cell| cell.comment.is_some())
        {
            return Err(format!("Conflicting comments at {}", address.to_a1()));
        }
        registry.validate(people, &messages)?;
        sheet.set_annotation(address.row, address.col, CellComment::Thread { messages });
    }
    Ok(relocated)
}

pub(super) fn write_parts(
    zip: &mut PackageWriter,
    n: usize,
    conversations: &[(&CellRef, &[CommentMessage])],
) -> io::Result<()> {
    zip.start_file(format!("xl/threadedComments/comments{n}.xml"))
        .map_err(io::Error::other)?;
    write!(zip, r#"<ThreadedComments xmlns="{NS}">"#)?;
    for (address, messages) in conversations {
        let cell = address.to_a1();
        for msg in *messages {
            write!(
                zip,
                r#"<threadedComment ref="{cell}" id="{}" personId="{}""#,
                guid(msg.id),
                guid(msg.person_id)
            )?;
            if let Some(parent) = msg.parent_id {
                write!(zip, r#" parentId="{}""#, guid(parent))?;
            }
            if let Some(created) = msg.created {
                write!(
                    zip,
                    r#" dT="{}""#,
                    created.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
                )?;
            }
            if let Some(done) = msg.done {
                write!(zip, r#" done="{done}""#)?;
            }
            write!(zip, "><text>{}</text>", encoded(&msg.text)?)?;
            if !msg.mentions.is_empty() {
                write!(zip, "<mentions>")?;
                for mention in &msg.mentions {
                    write!(
                        zip,
                        r#"<mention mentionpersonId="{}" mentionId="{}" startIndex="{}" length="{}"/>"#,
                        guid(mention.person_id),
                        guid(mention.id),
                        mention.start,
                        mention.length
                    )?;
                }
                write!(zip, "</mentions>")?;
            }
            write!(zip, "</threadedComment>")?;
        }
    }
    write!(zip, "</ThreadedComments>")
}
