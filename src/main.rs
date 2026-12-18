mod args;
mod b64;
mod client;
mod commands;
mod frame;
mod history;
mod login;
mod output;
mod project;
mod session;
mod skill;
mod source;
mod tolerant;
mod working_copy;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn print(value: &serde_json::Value) {
    println!("{value}");
}

fn usage_exit(message: &str) -> ! {
    eprintln!("{message}\nrun `spritesmith help` for the command list");
    print(&output::failure("invalid_usage", message, None));
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [v] if v == "--version" || v == "-V") {
        println!(
            "spritesmith {} ({})",
            env!("SPRITESMITH_VERSION"),
            env!("SPRITESMITH_REVISION")
        );
        return;
    }
    let parsed = match args::Parsed::parse(&args) {
        Ok(p) => p,
        Err(e) => usage_exit(&e.to_string()),
    };
    let mut words = parsed.words.clone();
    let asked_help = parsed.has("help") || words.first().is_some_and(|w| w == "help");
    if words.first().is_some_and(|w| w == "help") {
        words.remove(0);
    }
    if words.is_empty() {
        if asked_help {
            show_help(&parsed, &commands::help());
            return;
        }
        usage_exit("expected a command");
    }
    let Some((cmd, rest)) = commands::find(&words) else {
        let group = commands::COMMANDS
            .iter()
            .filter(|c| c.path.split(' ').next() == words.first().map(String::as_str))
            .map(|c| c.path)
            .collect::<Vec<_>>();
        if asked_help && group.is_empty() {
            usage_exit(&format!("unknown command {:?}", words[0]));
        }
        if asked_help {
            let text: String = commands::COMMANDS
                .iter()
                .filter(|c| group.contains(&c.path))
                .map(|c| format!("{}\n", commands::usage_line(c)))
                .collect();
            show_help(&parsed, &text);
            return;
        }
        if group.is_empty() {
            usage_exit(&format!("unknown command {:?}", words.join(" ")));
        }
        usage_exit(&format!("expected one of: {}", group.join(", ")));
    };
    if asked_help {
        show_help(&parsed, &commands::command_help(cmd));
        return;
    }
    for flag in parsed.used() {
        if !["json", "api", "help"].contains(&flag) && !cmd.flags.contains(&flag) {
            usage_exit(&format!(
                "--{flag} does not apply to `{}`; usage: {}",
                cmd.path,
                commands::usage_line(cmd)
            ));
        }
    }
    if rest.len() < cmd.min || rest.len() > cmd.max {
        usage_exit(&format!("usage: {}", commands::usage_line(cmd)));
    }
    let ctx = commands::Ctx {
        api: parsed.value("api").map(str::to_owned),
    };
    match commands::run(cmd, &rest, &parsed, &ctx) {
        Ok(result) => print(&output::success(&result)),
        Err(error) => {
            if let Some(usage) = error.downcast_ref::<output::Usage>() {
                usage_exit(&usage.0);
            }
            let message = error.to_string();
            eprintln!("{message}");
            let status = error.downcast_ref::<client::ApiError>().map(|e| e.status);
            print(&output::failure(
                if status.is_some() {
                    "api_error"
                } else {
                    "failed"
                },
                &message,
                status,
            ));
            std::process::exit(1);
        }
    }
}

fn show_help(parsed: &args::Parsed, text: &str) {
    if parsed.has("json") {
        print(&output::success(&serde_json::json!({"help": text})));
    } else {
        print!("{text}");
    }
}
