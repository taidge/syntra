//! Read by declared relationships, including layouts not currently in use.
use super::*;

type Rels = BTreeMap<String, Relationship>;

fn target<'a>(rels: &'a Rels, kind: &str) -> Result<Option<&'a str>, String> {
    let mut links = rels
        .values()
        .filter(|r| r.kind.ends_with(kind) && !r.external);
    let first = links.next();
    if links.next().is_some() {
        return Err(format!("Ambiguous {kind} relationship"));
    }
    Ok(first.map(|r| r.target.as_str()))
}

fn entries<'a>(root: &Node, rels: &'a Rels, kind: &str) -> Result<Vec<(u32, &'a str)>, String> {
    let tag = if kind == "/slideMaster" {
        "sldMasterId"
    } else {
        "sldLayoutId"
    };
    let mut entries = vec![];
    if let Some(list) = root.child(&format!("{tag}Lst")) {
        for node in list.children.iter().filter(|n| n.name == tag) {
            let id = node
                .attrs
                .get("id")
                .and_then(|i| i.parse().ok())
                .ok_or_else(|| format!("Missing {tag} number"))?;
            let link = node
                .attr("r:id")
                .and_then(|key| rels.get(key))
                .filter(|r| !r.external && r.kind.ends_with(kind))
                .ok_or_else(|| format!("Invalid {tag} relationship"))?;
            entries.push((id, link.target.as_str()));
        }
    }
    Ok(entries)
}

fn slots(
    root: &Node,
    theme: &Theme,
    warnings: &mut Vec<String>,
) -> Result<Vec<LayoutSlot>, String> {
    let mut slots = vec![];
    if let Some(tree) = root.child("cSld").and_then(|c| c.child("spTree")) {
        for shape in &tree.children {
            let Some(ph) = marker(shape) else { continue };
            let kind = ph.attr("type").unwrap_or("obj").to_owned();
            let index = ph
                .attr("idx")
                .unwrap_or("0")
                .parse()
                .map_err(|_| "Invalid placeholder index")?;
            let geometry =
                transform(shape).map(|_| bounds(shape, Inheritance::default(), warnings));
            slots.push(LayoutSlot {
                text_levels: text_levels(
                    shape
                        .child("txBody")
                        .and_then(|body| body.child("lstStyle")),
                    theme,
                ),
                placeholder: Placeholder { kind, index },
                geometry,
            });
        }
    }
    Ok(slots)
}

fn name(root: &Node, fallback: &str) -> String {
    root.child("cSld")
        .and_then(|c| c.attr("name"))
        .unwrap_or(fallback)
        .into()
}

struct Part {
    root: Node,
    rels: Rels,
    id: Option<u32>,
}

#[derive(Default)]
pub(super) struct Templates {
    parts: BTreeMap<String, Part>,
    themes: BTreeMap<String, Theme>,
    used: std::collections::HashSet<u32>,
    next: u32,
    owners: BTreeMap<Option<String>, usize>,
}

pub(super) struct Layers<'a> {
    pub layout_id: Option<u32>,
    pub layout: Option<&'a Node>,
    pub master: Option<&'a Node>,
    pub theme: Theme,
    pub theme_part: Option<String>,
}

impl Part {
    fn master(
        &self,
        archive: &mut Archive<'_>,
        id: u32,
        t: &Theme,
        theme_path: Option<&str>,
        deck: &mut Presentation,
        budget: &mut ImportBudget,
    ) -> Result<SlideMaster, String> {
        let background = read_background(
            archive,
            &self.root,
            &self.rels,
            t,
            theme_path,
            &mut deck.metadata.import_warnings,
            &mut budget.media,
        )?;
        let decorations = self.decorations(archive, t, &mut deck.metadata.import_warnings, budget);
        let style = t.presentation();
        let theme = if deck.masters.is_empty() {
            deck.theme = style;
            None
        } else {
            Some(style)
        };
        let text_styles = ["title", "body", "other"]
            .into_iter()
            .filter_map(|kind| {
                let node = self
                    .root
                    .child("txStyles")?
                    .child(&format!("{kind}Style"))?;
                let levels = text_levels(Some(node), t);
                (!levels.is_empty()).then_some((kind.to_owned(), levels))
            })
            .collect();
        Ok(SlideMaster {
            color_map: t.mapping,
            text_styles,
            id,
            name: name(&self.root, ""),
            theme,
            background,
            decorations,
            slots: slots(&self.root, t, &mut deck.metadata.import_warnings)?,
            layouts: vec![],
        })
    }

    fn decorations(
        &self,
        archive: &mut Archive<'_>,
        theme: &Theme,
        warnings: &mut Vec<String>,
        budget: &mut ImportBudget,
    ) -> Vec<SlideElement> {
        let Some(tree) = self.root.child("cSld").and_then(|c| c.child("spTree")) else {
            return vec![];
        };
        let mut context = Context {
            archive,
            rels: &self.rels,
            presentation_theme: theme.presentation(),
            cascade: None,
            theme: theme.clone(),
            placeholders: Placeholders::default(),
            warnings,
            ids: BTreeMap::new(),
            budget,
        };
        tree.children
            .iter()
            .filter(|node| marker(node).is_none())
            .filter_map(|node| context.object(node))
            .collect()
    }

    fn layout(
        &self,
        archive: &mut Archive<'_>,
        theme: &Theme,
        theme_path: Option<&str>,
        warnings: &mut Vec<String>,
        budget: &mut ImportBudget,
    ) -> Result<MasterLayout, String> {
        let kind = self.root.attr("type").unwrap_or("cust").to_owned();
        let mut colors = theme.clone();
        let color_map = read_override(&self.root)?;
        colors.mapping = color_map.resolve(theme.mapping, theme.mapping);
        Ok(MasterLayout {
            color_map,
            id: self.id.ok_or("Missing layout ID")?,
            name: name(&self.root, &kind),
            kind,
            hide_master_shapes: self.root.flag("showMasterSp") == Some(false),
            background: read_background(
                archive,
                &self.root,
                &self.rels,
                &colors,
                theme_path,
                warnings,
                &mut budget.media,
            )?,
            slots: slots(&self.root, &colors, warnings)?,
            decorations: self.decorations(archive, &colors, warnings, budget),
        })
    }
}

impl Templates {
    fn load(
        &mut self,
        archive: &mut Archive<'_>,
        path: &str,
        tag: &str,
        id: Option<u32>,
    ) -> Result<&Part, String> {
        if !self.parts.contains_key(path) {
            let root = xml::part(archive, path)?;
            if root.name != tag {
                return Err(format!("Expected {tag} at {path}"));
            }
            self.parts.insert(
                path.to_owned(),
                Part {
                    root,
                    rels: xml::relationships(archive, path)?,
                    id,
                },
            );
        } else if id.is_some() || self.parts[path].root.name != tag {
            return Err(format!("Conflicting template ownership at {path}"));
        }
        Ok(&self.parts[path])
    }

    fn load_theme(
        &mut self,
        archive: &mut Archive<'_>,
        path: Option<&str>,
    ) -> Result<Theme, String> {
        let Some(path) = path else {
            return Ok(theme(None));
        };
        if !self.themes.contains_key(path) {
            self.themes
                .insert(path.into(), theme(xml::optional(archive, path)?.as_ref()));
        }
        Ok(self.themes[path].clone())
    }

    pub fn read(
        archive: &mut Archive<'_>,
        presentation: &Node,
        rels: &Rels,
        deck: &mut Presentation,
        budget: &mut ImportBudget,
    ) -> Result<Self, String> {
        let mut cache = Self::default();
        for (id, path) in entries(presentation, rels, "/slideMaster")? {
            let part = cache.load(archive, path, "sldMaster", Some(id))?;
            let theme_path = target(&part.rels, "/theme")?.map(str::to_owned);
            let layouts = entries(&part.root, &part.rels, "/slideLayout")?
                .into_iter()
                .map(|(id, p)| (id, p.to_owned()))
                .collect::<Vec<_>>();
            let mut t = cache.load_theme(archive, theme_path.as_deref())?;
            let part = &cache.parts[path];
            t.mapping = master_map(&part.root)?;
            let mut master = part.master(archive, id, &t, theme_path.as_deref(), deck, budget)?;
            for (id, child) in layouts {
                let layout = cache.load(archive, &child, "sldLayout", Some(id))?;
                if target(&layout.rels, "/slideMaster")? != Some(path) {
                    return Err(format!("Layout {child} does not point back to {path}"));
                }
                master.layouts.push(layout.layout(
                    archive,
                    &t,
                    theme_path.as_deref(),
                    &mut deck.metadata.import_warnings,
                    budget,
                )?);
            }
            cache.owners.insert(Some(path.into()), deck.masters.len());
            deck.masters.push(master);
        }
        cache.used.extend(cache.parts.values().filter_map(|p| p.id));
        cache.next = 1 << 31;
        Ok(cache)
    }

    fn next_id(&mut self) -> Result<u32, String> {
        while !self.used.insert(self.next) {
            self.next = self.next.checked_add(1).ok_or("Template IDs exhausted")?;
        }
        Ok(self.next)
    }

    pub fn layers(
        &mut self,
        archive: &mut Archive<'_>,
        rels: &Rels,
        deck: &mut Presentation,
        budget: &mut ImportBudget,
    ) -> Result<Layers<'_>, String> {
        let path = target(rels, "/slideLayout")?;
        let owner = if let Some(path) = path {
            let part = self.load(archive, path, "sldLayout", None)?;
            target(&part.rels, "/slideMaster")?.map(str::to_owned)
        } else {
            None
        };
        let master_theme = if let Some(owner) = &owner {
            let master = self.load(archive, owner, "sldMaster", None)?;
            target(&master.rels, "/theme")?.map(str::to_owned)
        } else {
            None
        };
        let theme_part = master_theme.or(target(rels, "/theme")?.map(str::to_owned));
        let theme = self.load_theme(archive, theme_part.as_deref())?;
        // Some producers only link a layout from its slides. Register the
        // missing declaration once, preserving the original ownership.
        if let Some(path) = path
            && self.parts[path].id.is_none()
        {
            let mut colors = theme.clone();
            if let Some(p) = &owner {
                colors.mapping = master_map(&self.parts[p].root)?;
            }
            let index = if let Some(index) = self.owners.get(&owner) {
                *index
            } else {
                let id = self.next_id()?;
                let master = match &owner {
                    Some(path) => self.parts[path].master(
                        archive,
                        id,
                        &colors,
                        theme_part.as_deref(),
                        deck,
                        budget,
                    )?,
                    None => SlideMaster {
                        color_map: ColorMap::default(),
                        text_styles: BTreeMap::new(),
                        id,
                        name: String::new(),
                        theme: None,
                        background: Background::Inherit,
                        slots: vec![],
                        layouts: vec![],
                        decorations: vec![],
                    },
                };
                let index = deck.masters.len();
                self.owners.insert(owner.clone(), index);
                deck.masters.push(master);
                index
            };
            let id = self.next_id()?;
            let layout = self.parts.get_mut(path).unwrap();
            layout.id = Some(id);
            deck.masters[index].layouts.push(layout.layout(
                archive,
                &colors,
                theme_part.as_deref(),
                &mut deck.metadata.import_warnings,
                budget,
            )?);
        }
        let layout = path.map(|p| &self.parts[p]);
        let master = owner.map(|p| &self.parts[&p]);
        Ok(Layers {
            layout_id: layout.and_then(|p| p.id),
            layout: layout.map(|p| &p.root),
            master: master.map(|p| &p.root),
            theme,
            theme_part,
        })
    }
}
