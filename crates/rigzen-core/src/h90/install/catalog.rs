//! A playlist is a binding context. Only the scope and algorithm references
//! cross the boundary from the destination to the native program writer.
use super::{Buffer, Definition, Ids, canonical_id};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EMPTY: &str = "00000000-0000-0000-0000-000000000000";
#[cfg(test)]
pub(super) const ROOM: u32 = 6160897;
#[cfg(test)]
pub(super) const SPRING: u32 = 6161409;
#[cfg(test)]
pub(super) const ROTARY: u32 = 6030860;

pub(super) fn symbol(code: u32) -> Result<&'static str> {
    let book = &super::super::models::BOOK;
    if code == book.thru.code {
        return Ok("empty");
    }
    Ok(book
        .code(code)
        .context("unrecognized H90 effect code")?
        .product)
}

pub(super) fn codes(program: &Definition) -> [u32; 2] {
    [&program.a, &program.b].map(|side| side.algorithm.as_ref().map_or(0, |a| a.code))
}

impl Ids {
    pub(in crate::h90) fn read(raw: &[u8]) -> Result<(Self, [u32; 2])> {
        let b = Buffer(raw);
        let m = b.required(b.follow(0)?, 0)?;
        Self::metadata(&b, m)
    }

    pub(in crate::h90) fn metadata(b: &Buffer<'_>, m: usize) -> Result<(Self, [u32; 2])> {
        let id = |t, k| -> Result<String> {
            let value = b.text(t, k)?;
            ensure!(canonical_id(&value), "noncanonical H90 identity");
            Ok(value)
        };
        let program = id(m, 0)?;
        let scope = id(m, 10)?;
        let mut sides = [String::new(), String::new()];
        let mut references = sides.clone();
        let mut codes = [0, 0];
        for n in 0..2 {
            let s = b.required(m, 3 + n)?;
            sides[n] = id(s, 0)?;
            references[n] = id(s, 3)?;
            codes[n] = b.uint(s, 2)?;
            ensure!(
                id(s, 4)? == program && id(s, 6)? == scope,
                "inconsistent H90 parent or scope"
            );
        }
        ensure!(
            program != EMPTY && scope != EMPTY && references.iter().all(|r| r != EMPTY),
            "missing H90 binding"
        );
        Ok((
            Self {
                program,
                sides,
                scope,
                references,
            },
            codes,
        ))
    }

    pub(super) fn identities(&self) -> [&str; 3] {
        [&self.program, &self.sides[0], &self.sides[1]]
    }

    pub(super) fn ensure_fresh(&self, reserved: &BTreeSet<String>) -> Result<()> {
        let mut seen = BTreeSet::new();
        for id in self.identities() {
            ensure!(
                canonical_id(id)
                    && id != EMPTY
                    && !reserved.contains(id)
                    && seen.insert(id)
                    && id != self.scope
                    && !self.references.iter().any(|r| r == id),
                "H90 identity collision"
            );
        }
        Ok(())
    }

    pub(super) fn reserve(&self, reserved: &mut BTreeSet<String>) {
        reserved.extend(self.identities().into_iter().map(str::to_owned));
        reserved.extend(self.references.iter().cloned());
        reserved.insert(self.scope.clone());
    }
}

// The same product/version can be used on either side. Never infer a
// reference from a program title or silently use the compiler placeholder.
#[derive(Clone, Default)]
pub(super) struct Catalog {
    scope: Option<String>,
    entries: BTreeMap<u32, String>,
}

impl Catalog {
    pub(super) fn merge_references(&mut self, independent: &BTreeMap<u32, String>) -> Result<()> {
        for (&code, id) in independent {
            ensure!(
                self.entries
                    .get(&code)
                    .is_none_or(|existing| existing == id)
                    && !self
                        .entries
                        .iter()
                        .any(|(c, value)| *c != code && value == id),
                "H90 effect catalog conflicts with the saved playlist"
            );
        }
        self.entries.extend(independent.clone());
        Ok(())
    }
    pub(super) fn check(&self, ids: &Ids, codes: [u32; 2]) -> Result<()> {
        ensure!(self.scope.as_ref() == Some(&ids.scope), "H90 scope changed");
        for (code, value) in codes.into_iter().zip(&ids.references) {
            ensure!(
                self.entries.get(&code) == Some(value),
                "H90 algorithm reference changed"
            );
        }
        Ok(())
    }

    pub(super) fn check_scope(&mut self, ids: &Ids) -> Result<()> {
        ensure!(
            self.scope.get_or_insert_with(|| ids.scope.clone()) == &ids.scope,
            "mixed H90 scopes"
        );
        Ok(())
    }
    pub(super) fn register(&mut self, ids: &Ids, codes: [u32; 2]) -> Result<()> {
        self.check_scope(ids)?;
        for (code, value) in codes.into_iter().zip(&ids.references) {
            ensure!(
                value != &ids.scope && !self.entries.iter().any(|(c, v)| *c != code && v == value),
                "ambiguous H90 algorithm reference"
            );
            ensure!(
                self.entries.entry(code).or_insert_with(|| value.clone()) == value,
                "conflicting H90 algorithm reference"
            );
        }
        Ok(())
    }

    pub(super) fn bind(
        &self,
        codes: [u32; 2],
        mut make: impl FnMut(&str) -> Result<String>,
    ) -> Result<Ids> {
        let resolve = |code| -> Result<String> {
            let key = symbol(code)?;
            self.entries
                .get(&code)
                .cloned()
                .with_context(|| format!("missing H90 reference for {key}"))
        };
        Ok(Ids {
            program: make("program")?,
            sides: [make("a")?, make("b")?],
            scope: self
                .scope
                .clone()
                .context("missing H90 destination scope")?,
            references: [resolve(codes[0])?, resolve(codes[1])?],
        })
    }

    /// Resolve exactly the requested A and B references. Thru and an
    /// absent algorithm are represented by the catalog's empty symbol.
    pub(super) fn requirements(&self, definition: &Definition) -> Result<Value> {
        let [a, b] = codes(definition);
        let symbols = [symbol(a)?, symbol(b)?];
        let missing: BTreeSet<_> = [a, b]
            .into_iter()
            .zip(symbols)
            .filter_map(|(code, name)| (!self.entries.contains_key(&code)).then_some(name))
            .collect();
        Ok(json!({"sides":symbols,"missing":missing,
            "available":self.bind([a,b], |_| Ok(String::new())).is_ok()}))
    }

    pub(super) fn summary(&self) -> Value {
        json!(
            self.entries
                .keys()
                .filter_map(|code| symbol(*code).ok())
                .collect::<Vec<_>>()
        )
    }

    pub(super) fn simulated() -> Self {
        let entries = super::super::models::BOOK
            .codes()
            .map(|code| (code, synthetic(&format!("effect/{code}"))))
            .collect();
        Self {
            scope: Some(synthetic("scope")),
            entries,
        }
    }
}

// For repeatable in-memory rehearsals only. Version 8 keeps these separate
// from newly allocated version 4 identities for private staged candidates.
pub(super) fn synthetic(key: &str) -> String {
    let s = digest(format!("rigzen/simulation/v1/{key}").as_bytes());
    format!(
        "{}-{}-8{}-a{}-{}",
        &s[0..8],
        &s[8..12],
        &s[13..16],
        &s[17..20],
        &s[20..32]
    )
}

pub(super) fn fresh_id(_: &str) -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b)
        .map_err(|_| anyhow::anyhow!("no randomness available for H90 identities"))?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let text = format!("{:032x}", u128::from_be_bytes(b));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    ))
}
