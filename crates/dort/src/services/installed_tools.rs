//! Current installed-package discovery. Results are not stored as history.
use super::{declared_tools::provider_label, inspection_defaults::Inputs, tools};
use dort_core::{
    Error, Result,
    context::HostContext,
    model::{Provider, Tool},
    tools::inspection::{self, Query},
};
use serde::Serialize;
pub fn label(query: Query) -> &'static str {
    match query {
        Query::BrewFormulae => "Homebrew",
        Query::NpmGlobals => "npm",
    }
}
pub fn declared_as<'a>(
    scope: &'a inspection::Description,
    package: &'a inspection::Installation,
    declarations: &'a [Tool],
) -> impl Iterator<Item = &'a str> {
    let provider = match scope.query {
        Query::BrewFormulae => Provider::Brew,
        Query::NpmGlobals => Provider::Npm,
    };
    declarations.iter().filter_map(move |tool| {
        (tool.install.provider == provider
            && tool.install.package == package.package
            && scope.npm_binding.as_ref().is_none_or(|binding| {
                tool.install.runtime_tool.as_deref() == Some(binding.runtime_tool.as_str())
            }))
        .then_some(tool.id.as_str())
    })
}

const MAX_SCOPES: usize = 16;
const MAX_RECORDS: usize = 65_536;
#[derive(Serialize)]
pub struct Unavailable {
    pub provider: Query,
    pub reason: String,
}
pub struct Preview {
    queries: Vec<tools::Preview>,
    unavailable: Vec<Unavailable>,
}
pub struct Approval(Preview);
#[derive(Serialize)]
pub struct Review<'a> {
    pub inspections: Vec<tools::Review<'a>>,
    pub unavailable: &'a [Unavailable],
}
#[derive(Serialize)]
pub struct Current {
    pub reports: Vec<tools::Report>,
    pub unavailable: Vec<Unavailable>,
}
#[derive(Clone)]
pub struct Seed {
    pub query: Query,
    pub package: String,
    pub version: String,
    pub runtime: Option<String>,
}
pub fn prepare(host: &HostContext, input: Inputs) -> Result<Preview> {
    let npm_settings: Vec<_> = input
        .overrides
        .iter()
        .filter(|r| r.query == Query::NpmGlobals)
        .cloned()
        .collect();
    let mut npm_inventory = npm_settings.is_empty().then(|| input.npm_inventory(host));
    let defaults = input.detect(host, None);
    let mut queries = vec![];
    let mut unavailable = vec![];
    for choice in defaults.choices {
        let Some(request) = choice.request else {
            continue;
        };
        let provider = request.query;
        if provider == Query::NpmGlobals
            && let Some(preview) = npm_inventory.take()
        {
            match preview {
                Ok(preview) => queries.push(preview),
                Err(error) => unavailable.push(Unavailable {
                    provider,
                    reason: error.to_string(),
                }),
            }
            continue;
        }
        let requests = if provider == Query::NpmGlobals && !npm_settings.is_empty() {
            npm_settings.clone()
        } else {
            vec![request]
        };
        for request in requests {
            if queries.len() == MAX_SCOPES {
                return Err(Error::Invalid(
                    "Too many package-manager settings. Check a smaller environment.".into(),
                ));
            }
            match request.prepare(host) {
                Ok(preview) => queries.push(preview),
                Err(_) => unavailable.push(Unavailable {
                    provider,
                    reason: choice.reason.into(),
                }),
            }
        }
    }
    Ok(Preview {
        queries,
        unavailable,
    })
}
impl Preview {
    pub fn review(&self) -> Review<'_> {
        Review {
            inspections: self.queries.iter().map(tools::Preview::review).collect(),
            unavailable: &self.unavailable,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.queries.is_empty()
    }
    pub fn approve(self) -> Approval {
        Approval(self)
    }
}
impl Approval {
    pub fn review(&self) -> Review<'_> {
        self.0.review()
    }
    pub fn inspect(self) -> Result<Current> {
        self.inspect_with_progress(|_, _, _| {})
    }
    pub fn inspect_with_progress(
        self,
        mut progress: impl FnMut(&str, usize, usize),
    ) -> Result<Current> {
        let mut reports = vec![];
        let mut count = 0;
        let total = self.0.queries.len();
        for (index, preview) in self.0.queries.into_iter().enumerate() {
            let label = format!(
                "Reading {} packages",
                provider_label(preview.review().provider.query.provider())
            );
            progress(&label, index + 1, total);
            let report = preview.approve().inspect();
            if let inspection::Observation::Complete { installations } =
                &report.provider.observation
            {
                count += installations.len();
            }
            if count > MAX_RECORDS {
                return Err(Error::Invalid(
                    "The check returned too many results. Nothing was kept.".into(),
                ));
            }
            reports.push(report);
        }
        Ok(Current {
            reports,
            unavailable: self.0.unavailable,
        })
    }
}
impl Current {
    pub fn available(&self) -> bool {
        !self.reports.is_empty() && self.reports.iter().all(tools::Report::available)
    }
    pub fn rows(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.reports.iter().enumerate().flat_map(|(r, report)| {
            let count = match &report.provider.observation {
                inspection::Observation::Complete { installations } => installations.len(),
                _ => 0,
            };
            (0..count).map(move |p| (r, p))
        })
    }
    pub fn package(
        &self,
        row: (usize, usize),
    ) -> Option<(&inspection::Description, &inspection::Installation)> {
        let report = self.reports.get(row.0)?;
        let inspection::Observation::Complete { installations } = &report.provider.observation
        else {
            return None;
        };
        Some((&report.provider.description, installations.get(row.1)?))
    }
    pub fn seed(&self, row: (usize, usize), declarations: &[Tool]) -> Result<Seed> {
        let (scope, package) = self
            .package(row)
            .ok_or_else(|| Error::Invalid("Select an installed package first.".into()))?;
        Ok(Seed {
            query: scope.query,
            package: package.package.clone(),
            version: package.version.clone(),
            runtime: scope
                .npm_binding
                .as_ref()
                .map(|b| b.runtime_tool.clone())
                .or_else(|| {
                    if scope.query != Query::NpmGlobals {
                        return None;
                    }
                    let mut nodes = declarations.iter().filter(|tool| {
                        tool.install.provider == Provider::Brew
                            && tool.install.package.rsplit('/').next() == Some("node")
                    });
                    let node = nodes.next()?;
                    nodes.next().is_none().then(|| node.id.clone())
                }),
        })
    }
}
