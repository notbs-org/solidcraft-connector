//! The command line. `solidcraft-connector open` starts the same functions as a small window in
//! the browser.
use clap::{Args, Parser, Subcommand};
use nabs_values::Decimal;
use serde::Serialize;
use solidcraft_connector::{
    config::Config,
    costs::{Costs, costs, impact},
    documents::{Kept, Kind, export, export_folder, upload},
    live::Live,
    mapping::{Issue, Item, Plan},
    nabs::Nabs,
    panel::follow,
    solidcraft::{CadError, SolidCraft, State},
    sync::{Outcome, Report, compare, create_article, import, next_number, preview, where_used},
    text::{Language, explain},
    web,
};
use std::{
    error::Error,
    io::{self, BufRead, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

/// Brings SolidCraft assemblies into Not Another Business System.
/// The release this program was built for, such as 2026.12.29.1.
const VERSION: &str = match option_env!("CONNECTOR_VERSION") {
    Some(release) => release,
    None => "development",
};

#[derive(Parser)]
#[command(version = VERSION, about)]
struct Cli {
    /// Settings file; by default in your settings folder.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// de or en; by default the language of the system.
    #[arg(long, global = true, value_parser = language)]
    language: Option<Language>,
    /// Answer as JSON, for scripts.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Sign in to NABS with an API access and remember it.
    Connect {
        /// Such as https://erp.example.com
        #[arg(long)]
        url: String,
        #[arg(long)]
        client_id: String,
        /// Certificate of NABS as PEM, when it has one of its own.
        #[arg(long, value_name = "FILE")]
        ca_file: Option<PathBuf>,
        /// solidcraft-cli, when it is not on the PATH.
        #[arg(long, value_name = "FILE")]
        solidcraft: Option<PathBuf>,
    },
    /// Open the connector in the browser, for the designs in a folder.
    Open {
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// Do not start a browser, only print the address.
        #[arg(long)]
        no_browser: bool,
    },
    /// Show prices, stock and attributes inside SolidCraft while you design, until you stop it.
    Live {
        /// Put the panel into SolidCraft without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Show the structure of a design and what is missing in it. Needs no NABS.
    Read(Design),
    /// Show what an import would do. Changes nothing.
    Preview(Design),
    /// Import the bill of materials as a draft, after your yes.
    Import {
        #[command(flatten)]
        design: Design,
        /// Import without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Compare every assembly with NABS.
    Compare(Design),
    /// Material costs, stock and delivery times; with --then-… also what a change means.
    Costs {
        #[command(flatten)]
        design: Design,
        /// Compare with this configuration.
        #[arg(long, value_name = "NAME")]
        then_configuration: Option<String>,
        /// Compare with this parameter, such as length="3000 mm".
        #[arg(long, value_name = "NAME=VALUE", value_parser = parameter)]
        then_param: Vec<(String, String)>,
    },
    /// Write drawings, a picture, STEP, GLB and DXF, and keep drawings and picture in NABS.
    Documents {
        #[command(flatten)]
        design: Design,
        /// Where the files go; by default a folder beside the design.
        #[arg(long)]
        folder: Option<PathBuf>,
        /// Only write the files, upload nothing.
        #[arg(long)]
        export_only: bool,
    },
    /// Find articles by number or name.
    Search { text: String },
    /// Give a component the number of an existing article. Writes the design file.
    Assign {
        design: PathBuf,
        /// The component's name in SolidCraft; root for the design itself.
        component: String,
        sku: String,
    },
    /// Propose the next free article number of a series, such as CV-MB-. Reserves nothing.
    NextNumber { prefix: String },
    /// Create an article.
    Create { sku: String, name: String },
    /// Show the assemblies that use an article.
    WhereUsed { sku: String },
}

#[derive(Args)]
struct Design {
    design: PathBuf,
    /// Read this configuration.
    #[arg(short, long, value_name = "NAME")]
    configuration: Option<String>,
    /// Read with this parameter, such as length="3000 mm".
    #[arg(short, long = "param", value_name = "NAME=VALUE", value_parser = parameter)]
    parameters: Vec<(String, String)>,
}

impl Design {
    fn state(&self) -> State {
        State {
            configuration: self.configuration.clone(),
            parameters: self.parameters.clone(),
        }
    }
}

fn language(text: &str) -> Result<Language, String> {
    match text {
        "de" => Ok(Language::De),
        "en" => Ok(Language::En),
        _ => Err("de or en".into()),
    }
}

fn parameter(text: &str) -> Result<(String, String), String> {
    match text.split_once('=') {
        Some((name, value)) if !name.trim().is_empty() && !value.trim().is_empty() => {
            Ok((name.trim().to_owned(), value.trim().to_owned()))
        }
        _ => Err("NAME=VALUE".into()),
    }
}

type Outcomes<T> = Result<T, Box<dyn Error>>;

struct Run {
    language: Language,
    json: bool,
    path: PathBuf,
    config: Option<Config>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut language = cli.language.unwrap_or_else(Language::of_system);
    let result = (|| -> Outcomes<bool> {
        let path = match cli.config {
            Some(path) => path,
            None => Config::default_path()?,
        };
        let config = Config::load(&path)?;
        if let (None, Some(saved)) = (cli.language, config.as_ref().and_then(|c| c.language)) {
            language = saved;
        }
        let run = Run {
            language,
            json: cli.json,
            path,
            config,
        };
        run.task(cli.command)
    })();
    match result {
        Ok(true) => ExitCode::SUCCESS,
        // Said already: something has to be settled first.
        Ok(false) => ExitCode::from(2),
        Err(error) => {
            eprintln!("{}", explain(error.as_ref(), language));
            ExitCode::FAILURE
        }
    }
}

impl Run {
    fn say<'a>(&self, de: &'a str, en: &'a str) -> &'a str {
        self.language.pick(de, en)
    }

    fn answer(&self, value: &impl Serialize, text: impl FnOnce()) -> Outcomes<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(value)?);
        } else {
            text();
        }
        Ok(())
    }

    fn solidcraft(&self) -> SolidCraft {
        SolidCraft::new(self.config.as_ref().and_then(|c| c.solidcraft.as_deref()))
    }

    fn nabs(&self) -> Outcomes<Nabs> {
        let config = self.config.as_ref().ok_or(self.say(
            "Noch nicht mit NABS verbunden. Zuerst: solidcraft-connector connect",
            "Not connected to NABS yet. First: solidcraft-connector connect",
        ))?;
        Ok(Nabs::connect(config)?)
    }

    fn plan(&self, design: &Design) -> Outcomes<Plan> {
        let assembly = self.solidcraft().read(&design.design, &design.state())?;
        Ok(Plan::of(&assembly))
    }

    /// Prints what is missing in the design; false when that stops an import.
    fn issues(&self, plan: &Plan) -> bool {
        let blocked = plan.blocked();
        // What only informs is not said again beside what has to be settled.
        // How numbers are written is worth a line only where the design is the subject.
        for issue in plan
            .issues
            .iter()
            .filter(|i| i.blocks() || !blocked && !matches!(i, Issue::Rewritten { .. }))
        {
            let mark = if issue.blocks() { "✗" } else { "·" };
            eprintln!("{mark} {}", issue.text(self.language));
        }
        !blocked
    }

    fn task(&self, task: Task) -> Outcomes<bool> {
        match task {
            Task::Connect {
                url,
                client_id,
                ca_file,
                solidcraft,
            } => self.connect(url, client_id, ca_file, solidcraft)?,
            Task::Open { folder, no_browser } => web::serve(
                &folder,
                self.path.clone(),
                self.config.clone(),
                self.language,
                !no_browser,
            )?,
            Task::Live { yes } => return self.live(yes),
            Task::Read(design) => {
                let plan = self.plan(&design)?;
                self.answer(&plan, || structure(&plan.top, 0, self.language))?;
                return Ok(self.issues(&plan));
            }
            Task::Preview(design) => {
                let plan = self.plan(&design)?;
                if !self.issues(&plan) {
                    return Ok(false);
                }
                let report = preview(&self.nabs()?, &plan)?;
                self.answer(&report, || self.report(&report))?;
                return Ok(!report.conflicted());
            }
            Task::Import { design, yes } => return self.import(&design, yes),
            Task::Compare(design) => self.compare(&design)?,
            Task::Costs {
                design,
                then_configuration,
                then_param,
            } => {
                let changed = then_configuration.is_some() || !then_param.is_empty();
                // The change comes on top of the state the comparison starts from.
                let mut then = design.state();
                then.configuration = then_configuration.or(then.configuration);
                then.parameters.extend(then_param);
                return self.costs(&design, changed.then_some(then));
            }
            Task::Documents {
                design,
                folder,
                export_only,
            } => return self.documents(&design, folder, export_only),
            Task::Search { text } => {
                let found = self.nabs()?.search(&text)?;
                self.answer(&found, || {
                    for article in &found {
                        println!("{:<32} {}", article.sku, article.name);
                    }
                    if found.is_empty() {
                        println!(
                            "{}",
                            self.say("Kein Artikel gefunden.", "No article found.")
                        );
                    }
                })?;
            }
            Task::Assign {
                design,
                component,
                sku,
            } => {
                let article = self.nabs()?.article(&sku)?.ok_or_else(|| {
                    format!(
                        "{} {sku}",
                        self.say("Diesen Artikel gibt es nicht:", "No such article:")
                    )
                })?;
                self.solidcraft()
                    .assign(&design, &component, &article.sku, &article.id)?;
                self.answer(&article, || {
                    println!("{component} = {} {}", article.sku, article.name);
                })?;
            }
            Task::NextNumber { prefix } => {
                let sku = next_number(&self.nabs()?, &prefix)?;
                self.answer(&serde_json::json!({ "sku": sku }), || println!("{sku}"))?;
            }
            Task::Create { sku, name } => {
                let article = create_article(&self.nabs()?, &sku, &name)?;
                self.answer(&article, || println!("{} {}", article.sku, article.name))?;
            }
            Task::WhereUsed { sku } => {
                let used = where_used(&self.nabs()?, &sku)?;
                self.answer(&used, || {
                    for usage in &used {
                        println!(
                            "{:>8} × {}/{} {}",
                            usage.quantity, usage.sku, usage.revision, usage.name
                        );
                    }
                    if used.is_empty() {
                        println!("{}", self.say("Nirgends verbaut.", "Not used anywhere."));
                    }
                })?;
            }
        }
        Ok(true)
    }

    fn connect(
        &self,
        url: String,
        client_id: String,
        ca_file: Option<PathBuf>,
        solidcraft: Option<PathBuf>,
    ) -> Outcomes<()> {
        // Never as an argument: those can be read by every program on the computer.
        let client_secret = match std::env::var("NABS_CLIENT_SECRET") {
            Ok(secret) if !secret.is_empty() => secret,
            _ => {
                if io::stdin().is_terminal() {
                    eprint!("Client secret: ");
                    io::stderr().flush()?;
                }
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                line.trim().to_owned()
            }
        };
        let absolute = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
        let config = Config {
            url,
            client_id,
            client_secret,
            ca_file: ca_file.map(absolute),
            solidcraft: solidcraft
                .map(absolute)
                .or_else(|| self.config.as_ref()?.solidcraft.clone()),
            language: self.config.as_ref().and_then(|config| config.language),
        };
        let nabs = Nabs::connect(&config)?;
        config.save(&self.path)?;
        let company = nabs.company();
        self.answer(company, || {
            println!(
                "{} {}",
                self.say("Verbunden mit", "Connected to"),
                company.name.as_deref().unwrap_or(nabs.url())
            );
        })
    }

    /// Waits for SolidCraft, however often it is closed and opened again.
    fn live(&self, yes: bool) -> Outcomes<bool> {
        let nabs = self.nabs()?;
        let mut waiting = false;
        loop {
            let Some(live) = Live::find()? else {
                if !waiting {
                    println!(
                        "{}",
                        self.say(
                            "Warte auf SolidCraft. Dort muss unter Preferences > Assistant > Agents through MCP „Let AI agents connect“ an sein.",
                            "Waiting for SolidCraft. It needs Preferences > Assistant > Agents through MCP > \"Let AI agents connect\" turned on."
                        )
                    );
                    waiting = true;
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            waiting = false;
            let panel = match live.panel(self.language)? {
                Some(panel) => panel,
                None => {
                    if !yes
                        && !self.agreed(self.say(
                            "Den Bereich „NABS“ in SolidCraft einrichten? Er darf nur in den eigenen Ordner des Connectors schreiben.",
                            "Set up the \"NABS\" panel in SolidCraft? It may only write into the connector's own folder.",
                        ))?
                    {
                        return Ok(false);
                    }
                    live.install(self.language)?;
                    live.panel(self.language)?.ok_or(self.say(
                        "SolidCraft hat den Bereich nicht angenommen.",
                        "SolidCraft did not accept the panel.",
                    ))?
                }
            };
            println!(
                "{}",
                self.say(
                    "Verbunden. Der Bereich „NABS“ steht in SolidCraft. Beenden mit Strg+C.",
                    "Connected. The \"NABS\" panel is in SolidCraft. Stop with Ctrl+C."
                )
            );
            match follow(&live, &panel, &nabs, self.language) {
                Err(CadError::Lost(_)) | Ok(()) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Asks on the terminal; without one the answer is no.
    fn agreed(&self, question: &str) -> Outcomes<bool> {
        if !io::stdin().is_terminal() {
            eprintln!("{question} --yes");
            return Ok(false);
        }
        eprint!("{question} {} ", self.say("[j/N]", "[y/N]"));
        io::stderr().flush()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        Ok(["j", "ja", "y", "yes"].contains(&line.trim().to_lowercase().as_str()))
    }

    fn import(&self, design: &Design, yes: bool) -> Outcomes<bool> {
        let plan = self.plan(design)?;
        if !self.issues(&plan) {
            return Ok(false);
        }
        let nabs = self.nabs()?;
        let planned = preview(&nabs, &plan)?;
        if planned.conflicted() || planned.nothing_new() {
            self.answer(&planned, || self.report(&planned))?;
            return Ok(!planned.conflicted());
        }
        if !yes {
            self.report(&planned);
            if !io::stdin().is_terminal() {
                eprintln!(
                    "{}",
                    self.say("Zum Übernehmen --yes angeben.", "Add --yes to import.")
                );
                return Ok(false);
            }
            eprint!("{} ", self.say("Übernehmen? [j/N]", "Import? [y/N]"));
            io::stderr().flush()?;
            let mut line = String::new();
            io::stdin().lock().read_line(&mut line)?;
            if !["j", "ja", "y", "yes"].contains(&line.trim().to_lowercase().as_str()) {
                println!("{}", self.say("Nichts geändert.", "Nothing changed."));
                return Ok(false);
            }
        }
        let report = import(&nabs, &plan, &Nabs::new_key())?;
        self.answer(&report, || {
            self.report(&report);
            println!(
                "{}\n{}",
                self.say(
                    "Übernommen. Freigeben in NABS, Unterbaugruppen zuerst:",
                    "Imported. Release it in NABS, subassemblies first:"
                ),
                nabs.bom_link(plan.top.sku.as_deref().unwrap_or_default())
            );
        })?;
        Ok(true)
    }

    fn report(&self, report: &Report) {
        for article in &report.articles.created {
            println!(
                "+ {:<10} {:<32} {}",
                self.say("Artikel", "article"),
                article.sku,
                article.name
            );
        }
        for revision in &report.revisions {
            let outcome = match revision.outcome {
                Outcome::Created => self.say("neuer Entwurf", "new draft"),
                Outcome::Unchanged => self.say("unverändert", "unchanged"),
                Outcome::Conflict => self.say(
                    "gesperrt: jemand bearbeitet den Entwurf in NABS",
                    "blocked: somebody edits the draft in NABS",
                ),
            };
            println!(
                "{} {:<10} {:<32} {outcome}",
                match revision.outcome {
                    Outcome::Created => "+",
                    Outcome::Unchanged => "=",
                    Outcome::Conflict => "✗",
                },
                self.say("Stückliste", "BOM"),
                revision.identifier
            );
        }
        for article in &report.articles.updated {
            println!(
                "~ {:<10} {:<32} {}",
                self.say("Artikel", "article"),
                article.sku,
                self.say("Gewicht wird ergänzt", "weight is filled in"),
            );
        }
        if !report.without_kind.is_empty() {
            println!(
                "! {}: {}",
                self.say(
                    "Gewicht noch nicht in NABS. Dort zuerst die Art des Artikels wählen, dann erneut übernehmen",
                    "Weight not in NABS yet. Choose the kind of the article there first, then import again"
                ),
                report.without_kind.join(", ")
            );
        }
        for conflict in &report.conflicts {
            let stored = conflict.stored.as_deref().unwrap_or("-");
            println!(
                "! {:<10} {:<32} {}: {} ({}: {})",
                conflict.field,
                conflict.sku,
                self.say("bleibt in NABS", "stays in NABS"),
                stored,
                self.say("im CAD", "in the design"),
                conflict.imported.as_deref().unwrap_or("-"),
            );
        }
    }

    fn compare(&self, design: &Design) -> Outcomes<()> {
        let plan = self.plan(design)?;
        self.issues(&plan);
        let compared = compare(&self.nabs()?, &plan)?;
        self.answer(&compared, || {
            for assembly in &compared {
                let state = match &assembly.against {
                    None => self.say("noch nicht in NABS", "not in NABS yet").to_owned(),
                    Some(against) if assembly.same() => {
                        format!("= {}", against.revision)
                    }
                    Some(against) => format!("≠ {}", against.revision),
                };
                println!("{:<32} {state}", assembly.sku);
                if assembly.revision_differs() {
                    let stored = assembly
                        .against
                        .as_ref()
                        .and_then(|a| a.cad_revision.as_deref());
                    println!(
                        "    {} {} → {}",
                        self.say("CAD-Revision", "CAD revision"),
                        stored.unwrap_or("-"),
                        assembly.cad_revision.as_deref().unwrap_or("-")
                    );
                }
                for change in &assembly.changes {
                    let show = |value: Option<Decimal>| {
                        value.map_or_else(|| "-".to_owned(), |value| value.to_string())
                    };
                    println!(
                        "    {:<28} {} → {}  {}",
                        change.sku,
                        show(change.nabs),
                        show(change.cad),
                        change.name
                    );
                }
            }
        })
    }

    fn costs(&self, design: &Design, then: Option<State>) -> Outcomes<bool> {
        let plan = self.plan(design)?;
        if !self.issues(&plan) {
            return Ok(false);
        }
        let Some(then) = then else {
            let costs = costs(&self.nabs()?, &plan)?;
            self.answer(&costs, || self.show_costs(&costs))?;
            return Ok(true);
        };
        let changed = Plan::of(&self.solidcraft().read(&design.design, &then)?);
        if changed.blocked() {
            return Ok(self.issues(&changed));
        }
        let impact = impact(&self.nabs()?, &plan, &changed)?;
        self.answer(&impact, || {
            for shift in &impact.shifts {
                println!(
                    "{:<32} {} → {} {}  {}",
                    shift.sku,
                    shift.before,
                    shift.after,
                    self.language.unit(shift.unit),
                    shift.name
                );
            }
            println!();
            self.show_costs(&impact.after);
            match &impact.difference {
                Some(money) => println!(
                    "{}: {}{} {}",
                    self.say("Unterschied beim Material", "Difference in material"),
                    if money.minor_units() > 0 { "+" } else { "" },
                    money.amount(),
                    money.currency().as_str()
                ),
                None => println!(
                    "{}",
                    self.say(
                        "Kein Kostenvergleich: mindestens eine Summe ist unvollständig.",
                        "No cost comparison: at least one total is incomplete."
                    )
                ),
            }
        })?;
        Ok(true)
    }

    fn show_costs(&self, costs: &Costs) {
        for line in &costs.lines {
            let days = line
                .delivery_days
                .map(|days| format!("{days} {}", self.say("Tage", "days")));
            let stock = match &line.stock {
                Some(stock) => format!(
                    "{} {}{}",
                    stock.available,
                    self.say("verfügbar", "available"),
                    if line.short { " ✗" } else { "" }
                ),
                None if costs.stock_unknown => {
                    self.say("Bestand unbekannt", "stock unknown").into()
                }
                None => self.say("nichts auf Lager", "none in stock").into(),
            };
            println!(
                "{:<32} {:>8} {:<3}  {:<20}  {:<24}  {:>8}  {}",
                line.need.sku,
                line.need.quantity.to_string(),
                self.language.unit(line.need.unit),
                line.price
                    .as_deref()
                    .unwrap_or(self.say("kein Preis", "no price")),
                line.supplier
                    .as_deref()
                    .unwrap_or(self.say("kein Lieferant", "no supplier")),
                days.as_deref().unwrap_or("-"),
                stock
            );
        }
        println!();
        let material = self.say("Material je Stück", "Material for one piece");
        match &costs.total {
            Some(money) => println!(
                "{material}: {} {}",
                money.amount(),
                money.currency().as_str()
            ),
            None if costs.withheld => println!(
                "{material}: {}",
                self.say(
                    "Der API-Zugang darf keine Einkaufspreise sehen.",
                    "The API access may not see purchase prices."
                )
            ),
            None if costs.draft_in_work => println!(
                "{material}: {}",
                self.say(
                    "nicht berechenbar, solange jemand den Entwurf in NABS bearbeitet",
                    "cannot be worked out while somebody edits the draft in NABS"
                )
            ),
            None => println!(
                "{material}: {} ({})",
                self.say(
                    "unvollständig, Preise fehlen",
                    "incomplete, prices are missing"
                ),
                costs.without_price.join(", ")
            ),
        }
        println!(
            "{}",
            self.say(
                "Ohne Fertigung: Arbeitszeit kalkuliert NABS erst im Angebot.",
                "Without manufacturing: NABS calculates labour in the quotation."
            )
        );
        if let Some(days) = costs.longest_delivery_days {
            println!(
                "{}: {days} {}",
                self.say(
                    "Längste Lieferzeit fehlender Teile",
                    "Longest delivery time of missing parts"
                ),
                self.say("Tage", "days")
            );
        }
    }

    fn documents(
        &self,
        design: &Design,
        folder: Option<PathBuf>,
        export_only: bool,
    ) -> Outcomes<bool> {
        let plan = self.plan(design)?;
        if !self.issues(&plan) {
            return Ok(false);
        }
        let nabs = if export_only {
            None
        } else {
            Some(self.nabs()?)
        };
        let folder = folder.unwrap_or_else(|| export_folder(&design.design));
        let outputs = export(
            &self.solidcraft(),
            &design.design,
            &design.state(),
            &plan,
            &folder,
        )?;
        let mut results = Vec::new();
        for output in outputs {
            let kept = match &nabs {
                Some(nabs) if output.kind != Kind::Model => Some(upload(nabs, &output)?),
                _ => None,
            };
            if !self.json {
                let state = match kept {
                    None => self.say("nur auf diesem Rechner", "on this computer only"),
                    Some(Kept::New) => self.say("neu in NABS", "new in NABS"),
                    Some(Kept::NewVersion) => {
                        self.say("neue Version in NABS", "new version in NABS")
                    }
                    Some(Kept::Unchanged) => self.say("unverändert in NABS", "unchanged in NABS"),
                };
                println!("{}  {state}", output.path.display());
            }
            results.push(serde_json::json!({ "file": output, "nabs": kept }));
        }
        self.answer(&results, || ())?;
        Ok(true)
    }
}

fn structure(item: &Item, depth: usize, language: Language) {
    let details: Vec<&str> = [
        &item.revision,
        &item.drawing_number,
        &item.material,
        &item.finish,
    ]
    .into_iter()
    .flatten()
    .map(String::as_str)
    .collect();
    println!(
        "{:indent$}{} {} × {}  {}  {}",
        "",
        item.quantity,
        language.unit(item.unit),
        item.sku.as_deref().unwrap_or("???"),
        item.name,
        details.join(" · "),
        indent = depth * 2
    );
    for inner in &item.items {
        structure(inner, depth + 1, language);
    }
}
