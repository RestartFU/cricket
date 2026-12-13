mod targets;
use crate::{Player, protocol::*};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, HashSet};
pub use targets::Target;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    String,
    Int,
    Float,
    Position,
    Target,
    Text,
}
impl Kind {
    fn id(self) -> u32 {
        use constants::*;
        (COMMAND_ARG_VALID
            | match self {
                Self::Int => COMMAND_ARG_TYPE_INT,
                Self::Float => COMMAND_ARG_TYPE_FLOAT,
                Self::Position => COMMAND_ARG_TYPE_POSITION,
                Self::Target => COMMAND_ARG_TYPE_TARGET,
                Self::String => COMMAND_ARG_TYPE_STRING,
                Self::Text => COMMAND_ARG_TYPE_RAW_TEXT,
            }) as u32
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Argument {
    String(String),
    Int(i32),
    Float(f64),
    Position([f64; 3]),
    Target(String),
    Text(String),
}
#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: String,
    pub kind: Kind,
    pub optional: bool,
}
#[derive(Clone, Debug)]
pub struct Definition {
    pub name: String,
    pub description: String,
    pub aliases: Vec<String>,
    pub overloads: Vec<Vec<Parameter>>,
}
fn token(line: &mut &str) -> Result<String> {
    *line = line.trim_start();
    ensure!(!line.is_empty(), "missing argument");
    if let Some(tail) = line.strip_prefix('"') {
        let mut escaped = false;
        let mut text = String::new();
        for (i, c) in tail.char_indices() {
            if escaped {
                text.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                *line = &tail[i + 1..];
                return Ok(text);
            } else {
                text.push(c);
            }
        }
        bail!("unclosed quote");
    }
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    *line = rest;
    Ok(word.to_owned())
}
fn parse(params: &[Parameter], mut line: &str, pos: [f64; 3]) -> Result<Vec<Argument>> {
    let mut values = vec![];
    for param in params {
        if param.optional && line.trim().is_empty() {
            break;
        }
        let value = match param.kind {
            Kind::String => Argument::String(token(&mut line)?),
            Kind::Target => Argument::Target(token(&mut line)?),
            Kind::Int => Argument::Int(token(&mut line)?.parse()?),
            Kind::Float => {
                let n = token(&mut line)?.parse::<f64>()?;
                ensure!(n.is_finite(), "invalid number");
                Argument::Float(n)
            }
            Kind::Position => {
                let mut xyz = pos;
                for v in &mut xyz {
                    let t = token(&mut line)?;
                    if let Some(offset) = t.strip_prefix('~') {
                        if !offset.is_empty() {
                            *v += offset.parse::<f64>()?
                        }
                    } else {
                        *v = t.parse()?
                    }
                    ensure!(v.is_finite(), "invalid position");
                }
                Argument::Position(xyz)
            }
            Kind::Text => {
                let s = line.trim_start();
                ensure!(!s.is_empty(), "missing text");
                line = "";
                Argument::Text(s.into())
            }
        };
        values.push(value);
    }
    ensure!(line.trim().is_empty(), "too many arguments");
    Ok(values)
}
impl Definition {
    pub fn parse(&self, line: &str, pos: [f64; 3]) -> Result<Vec<Argument>> {
        if self.overloads.is_empty() {
            return parse(&[], line, pos);
        }
        self.overloads
            .iter()
            .find_map(|p| parse(p, line, pos).ok())
            .context("invalid command arguments")
    }
}
type Run = Box<dyn Fn(&mut Player, &[Argument]) -> Result<Vec<String>> + Send + Sync>;
#[derive(Default)]
pub struct Commands {
    entries: Vec<(Definition, Run)>,
    names: HashMap<String, usize>,
}
impl Commands {
    pub fn register(
        &mut self,
        def: Definition,
        run: impl Fn(&mut Player, &[Argument]) -> Result<Vec<String>> + Send + Sync + 'static,
    ) -> Result<()> {
        let mut seen = HashSet::new();
        for name in std::iter::once(&def.name).chain(&def.aliases) {
            ensure!(
                !name.is_empty() && !name.contains(char::is_whitespace) && !name.starts_with('/'),
                "invalid command"
            );
            let key = name.to_lowercase();
            ensure!(
                !self.names.contains_key(&key) && seen.insert(key),
                "duplicate command"
            );
        }
        for params in &def.overloads {
            for pair in params.windows(2) {
                ensure!(
                    pair[0].kind != Kind::Text && (!pair[0].optional || pair[1].optional),
                    "invalid parameter order"
                );
            }
        }
        for key in seen {
            self.names.insert(key, self.entries.len());
        }
        self.entries.push((def, Box::new(run)));
        Ok(())
    }
    pub fn execute(&self, p: &mut Player, command: &str) -> Result<Vec<String>> {
        let (name, tail) = command
            .trim()
            .trim_start_matches('/')
            .split_once(char::is_whitespace)
            .unwrap_or((command.trim().trim_start_matches('/'), ""));
        let index = self
            .names
            .get(&name.to_lowercase())
            .context("unknown command")?;
        let (def, run) = &self.entries[*index];
        let args = def.parse(tail, p.data.position)?;
        run(p, &args)
    }
    pub fn available(&self) -> AvailableCommands {
        let mut list = AvailableCommands::default();
        for (def, _) in &self.entries {
            let aliases_offset = if def.aliases.is_empty() {
                u32::MAX
            } else {
                let index = list.enums.len() as u32;
                let value_indices = def
                    .aliases
                    .iter()
                    .chain([&def.name])
                    .map(|alias| {
                        let n = list.enum_values.len() as u32;
                        list.enum_values.push(alias.clone());
                        n
                    })
                    .collect();
                list.enums.push(CommandEnum {
                    kind: format!("{}Aliases", def.name),
                    value_indices,
                });
                index
            };
            let mut overloads: Vec<_> = def
                .overloads
                .iter()
                .map(|params| CommandOverload {
                    chaining: false,
                    parameters: params
                        .iter()
                        .map(|p| CommandParameter {
                            name: p.name.clone(),
                            kind: p.kind.id(),
                            optional: p.optional,
                            options: 0,
                        })
                        .collect(),
                })
                .collect();
            if overloads.is_empty() {
                overloads.push(CommandOverload::default())
            }
            list.commands.push(Command {
                name: def.name.clone(),
                description: def.description.clone(),
                aliases_offset,
                overloads,
                ..Default::default()
            });
        }
        list
    }
}
