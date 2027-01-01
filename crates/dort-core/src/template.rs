use crate::observation::sensitive_content;
use minijinja::{
    Environment, ErrorKind, State, UndefinedBehavior, Value, syntax::SyntaxConfig, value::ValueKind,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
};

mod policy;

pub const SOURCE_LIMIT: usize = 64 * 1024;
pub const VALUE_LIMIT: usize = 16 * 1024;
pub const OUTPUT_LIMIT: usize = 128 * 1024;
pub const CONTEXT_LIMIT: usize = 256 * 1024;
pub const LIST_LIMIT: usize = 32;
const CONTEXT_ITEMS: usize = 16 * 1024;
const PROGRAM: &str = "template";
const NAMESPACES: [&str; 3] = ["host", "inputs", "local"];
/// Names that carry a namespace instead of one value.
pub fn is_namespace(name: &str) -> bool {
    NAMESPACES.contains(&name)
}

type TextTransform = fn(&str) -> String;
const ASCII_FILTERS: [(&str, TextTransform); 2] = [
    ("upper_ascii", str::to_ascii_uppercase),
    ("lower_ascii", str::to_ascii_lowercase),
];

pub type Context = BTreeMap<String, Input>;

#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    Text(String),
    List(Vec<String>),
    Map(Context),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Issue {
    #[error("The template is larger than 64 KiB. Shorten it or split it into smaller templates.")]
    SourceLimit,
    #[error(
        "The template looks like it contains credentials or a private key. Remove them before saving it."
    )]
    SensitiveSource,
    #[error("The template has a syntax error. Check the indicated line.")]
    JinjaSyntax,
    #[error(
        "This template uses a feature Dort does not support. Use substitutions, conditions or simple loops instead."
    )]
    UnsupportedSyntax,
    #[error(
        "The template names a group of values without choosing one. Use a name such as host.os, inputs.theme or local.editor."
    )]
    Namespace,
    #[error(
        "The template is too complex for Dort to read. Simplify it or split it into smaller templates."
    )]
    SyntaxLimit,
    #[error(
        "An input has a name or value Dort cannot use. Use text or lists. Use named groups only for host, inputs and local."
    )]
    InvalidContext,
    #[error(
        "The inputs exceed a size limit. Use up to 256 KiB total, 16 KiB per text value and 32 items per list."
    )]
    ContextLimit,
    #[error(
        "A template input may contain credentials or a private key. Remove it before generating the file."
    )]
    SensitiveInput,
    #[error("The template refers to a name that has no value.")]
    MissingInput,
    #[error("A value on this line is the wrong type. Loops need lists and text filters need text.")]
    InvalidValue,
    #[error("The template uses too many steps to generate the file. Use fewer or smaller loops.")]
    RenderLimit,
    #[error("The generated text is larger than 128 KiB. Shorten the output.")]
    OutputLimit,
    #[error(
        "The generated text may contain credentials or a private key. Remove them from the template or its inputs."
    )]
    SensitiveOutput,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Template {id:?}{location}: {issue}", location = Location(*.line))]
pub struct TemplateError {
    pub id: String,
    pub line: Option<usize>,
    pub issue: Issue,
}

struct Location(Option<usize>);

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.0 {
            write!(f, " at line {line}")?;
        }
        Ok(())
    }
}

pub struct Template {
    id: String,
    environment: Environment<'static>,
    names: BTreeSet<String>,
}

impl Template {
    pub fn compile(id: &str, source: &str) -> Result<Self, TemplateError> {
        let error = |issue, line| diagnostic(id, issue, line);
        if source.len() > SOURCE_LIMIT {
            return Err(error(Issue::SourceLimit, None));
        }
        if sensitive_content(source.as_bytes()) {
            return Err(error(Issue::SensitiveSource, None));
        }

        let mut environment = environment();
        let lowered = policy::validate(source, environment.syntax().clone())
            .map_err(|(issue, line)| error(issue, line))?;
        environment
            .add_template_owned(PROGRAM, lowered.into_owned())
            .map_err(|err| error(Issue::JinjaSyntax, err.line()))?;
        let names = environment
            .get_template(PROGRAM)
            .expect("compiled template")
            .undeclared_variables(true)
            .into_iter()
            .collect();
        Ok(Self {
            id: id.to_owned(),
            environment,
            names,
        })
    }

    /// Possible input references, including references in branches that may not run.
    pub fn input_names(&self) -> &BTreeSet<String> {
        &self.names
    }

    /// Return complete text or a diagnostic. No partial output leaves this method.
    pub fn render(&self, context: &Context) -> Result<String, TemplateError> {
        let error = |issue, line| diagnostic(&self.id, issue, line);
        validate_context(&self.id, context)?;
        let template = self
            .environment
            .get_template(PROGRAM)
            .expect("compiled template");
        let mut output = BoundedOutput::default();
        template
            .render_captured_to(jinja_context(context), &mut output)
            .map_err(|err| {
                let issue = match err.kind() {
                    ErrorKind::UndefinedError => Issue::MissingInput,
                    ErrorKind::OutOfFuel => Issue::RenderLimit,
                    ErrorKind::WriteFailure => Issue::OutputLimit,
                    _ => Issue::InvalidValue,
                };
                error(issue, err.line())
            })?;
        if sensitive_content(&output.0) {
            return Err(error(Issue::SensitiveOutput, None));
        }
        Ok(String::from_utf8(output.0).expect("renderer writes UTF-8"))
    }
}

pub(crate) fn validate_context(id: &str, context: &Context) -> Result<(), TemplateError> {
    ContextBudget::default()
        .check_map(context, Layer::Root)
        .map_err(|issue| diagnostic(id, issue, None))
}

fn diagnostic(id: &str, issue: Issue, line: Option<usize>) -> TemplateError {
    TemplateError {
        id: id.to_owned(),
        line,
        issue,
    }
}

fn environment() -> Environment<'static> {
    let mut environment = Environment::empty();
    environment.set_undefined_behavior(UndefinedBehavior::Strict);
    environment.set_recursion_limit(32);
    environment.set_syntax(
        SyntaxConfig::builder()
            .keep_trailing_newline(true)
            .build()
            .expect("valid syntax"),
    );
    environment.set_fuel(Some(100_000));
    environment.add_test("defined", |value: Value| !value.is_undefined());
    for (name, transform) in ASCII_FILTERS {
        environment.add_filter(name, move |state: &State, value: Value| {
            ascii_filter(state, value, transform)
        });
    }
    environment.add_filter(policy::LIST_FILTER, require_list);
    environment
}

fn ascii_filter(
    state: &State,
    value: Value,
    transform: TextTransform,
) -> Result<String, minijinja::Error> {
    if value.is_undefined() {
        return Err(ErrorKind::UndefinedError.into());
    }
    let text = value
        .as_str()
        .filter(|text| text.len() <= VALUE_LIMIT)
        .ok_or(ErrorKind::NonPrimitive)?;
    state.consume_fuel(text.len() as u64)?;
    Ok(transform(text))
}

fn require_list(state: &State, value: Value) -> Result<Value, minijinja::Error> {
    if value.is_undefined() {
        return Err(ErrorKind::UndefinedError.into());
    }
    if value.kind() != ValueKind::Seq {
        return Err(ErrorKind::NonPrimitive.into());
    }
    let len = value
        .len()
        .filter(|&len| len <= LIST_LIMIT)
        .ok_or(ErrorKind::NonPrimitive)?;
    state.consume_fuel(len as u64)?;
    if value.try_iter()?.any(|item| item.is_undefined()) {
        return Err(ErrorKind::UndefinedError.into());
    }
    Ok(value)
}

pub fn is_input_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Default)]
struct ContextBudget {
    bytes: usize,
    items: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    Root,
    Namespace,
}

impl ContextBudget {
    fn check_map(&mut self, context: &Context, layer: Layer) -> Result<(), Issue> {
        self.add_items(context.len())?;
        for (name, value) in context {
            self.add_bytes(name.len())?;
            if !is_input_name(name) {
                return Err(Issue::InvalidContext);
            }
            let namespace = layer == Layer::Root && NAMESPACES.contains(&name.as_str());
            match value {
                Input::Map(map) if namespace => self.check_map(map, Layer::Namespace)?,
                Input::Map(_) => return Err(Issue::InvalidContext),
                Input::Text(text) => self.text(text)?,
                Input::List(list) => {
                    if list.len() > LIST_LIMIT {
                        return Err(Issue::ContextLimit);
                    }
                    self.add_items(list.len())?;
                    for item in list {
                        self.text(item)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn text(&mut self, value: &str) -> Result<(), Issue> {
        if value.len() > VALUE_LIMIT {
            return Err(Issue::ContextLimit);
        }
        self.add_bytes(value.len())?;
        if sensitive_content(value.as_bytes()) {
            return Err(Issue::SensitiveInput);
        }
        Ok(())
    }

    fn add_items(&mut self, amount: usize) -> Result<(), Issue> {
        self.items = self.items.saturating_add(amount);
        (self.items <= CONTEXT_ITEMS)
            .then_some(())
            .ok_or(Issue::ContextLimit)
    }

    fn add_bytes(&mut self, amount: usize) -> Result<(), Issue> {
        self.bytes = self.bytes.saturating_add(amount);
        (self.bytes <= CONTEXT_LIMIT)
            .then_some(())
            .ok_or(Issue::ContextLimit)
    }
}

/// Root names and the `inputs` namespace hold the same values. `local` stays opt-in.
fn jinja_context(context: &Context) -> Value {
    let mut root = BTreeMap::new();
    let mut inputs = BTreeMap::new();
    for (name, value) in context {
        if matches!(value, Input::Map(_)) {
            continue;
        }
        let value = engine_value(value);
        inputs.insert(name.as_str(), value.clone());
        root.insert(name.as_str(), value);
    }
    if let Some(Input::Map(map)) = context.get("inputs") {
        for (name, value) in map {
            inputs.insert(name.as_str(), engine_value(value));
        }
    }
    root.insert("inputs", Value::from_pairs(inputs));
    for name in ["host", "local"] {
        let values = match context.get(name) {
            Some(value) => engine_value(value),
            None => Value::from(BTreeMap::<String, Value>::new()),
        };
        root.insert(name, values);
    }
    Value::from_pairs(root)
}

fn engine_value(input: &Input) -> Value {
    match input {
        Input::Text(text) => Value::from(text.as_str()),
        Input::List(list) => Value::from(
            list.iter()
                .map(|item| Value::from(item.as_str()))
                .collect::<Vec<_>>(),
        ),
        Input::Map(map) => Value::from_pairs(
            map.iter()
                .map(|(key, value)| (key.as_str(), engine_value(value))),
        ),
    }
}

#[derive(Default)]
struct BoundedOutput(Vec<u8>);

impl io::Write for BoundedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > OUTPUT_LIMIT - self.0.len() {
            return Err(io::Error::other("output limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
