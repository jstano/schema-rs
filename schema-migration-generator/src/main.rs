use chrono::Utc;
use clap::{Arg, ArgAction, Command};
use schema_diff::{ChangeSet, SchemaDiffEngine};
use schema_model::builder::SchemaBuilder;
use schema_model::model::database_model::DatabaseModel;
use schema_model::model::schema::Schema;
use schema_model::model::types::DatabaseType;
use schema_parser::parse_database_xml;
use std::fs;

use schema_migration_generator::source::{read_file_against_head, read_schema_source};
use schema_migration_generator::{create_generator_with_versions, generate_migration_path};

pub fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {}", error);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments = Command::new("schema-migration-generator")
        .version("1.0")
        .author("Jeff Stano <jeff@stano.com>")
        .about("Generates a SQL migration from the differences between two database schemas")
        .arg_required_else_help(true)
        .arg(
            Arg::new("database-type")
                .long("database-type")
                .value_name("TYPE")
                .value_parser(["postgresql", "sqlite", "sqlserver"])
                .required(true)
                .ignore_case(true)
                .help("Sets the database type"),
        )
        .arg(
            Arg::new("old")
                .long("old")
                .value_name("SOURCE")
                .required_unless_present("file")
                .conflicts_with("file")
                .help("Sets the old (current) schema source: a file path, or a git '<rev>:<path>' reference (e.g. HEAD:schema.xml)"),
        )
        .arg(
            Arg::new("new")
                .long("new")
                .value_name("SOURCE")
                .required_unless_present("file")
                .conflicts_with("file")
                .help("Sets the new (target) schema source: a file path, or a git '<rev>:<path>' reference (e.g. HEAD:schema.xml)"),
        )
        .arg(
            Arg::new("file")
                .long("file")
                .value_name("FILE")
                .conflicts_with_all(["old", "new"])
                .help("Shortcut: diffs FILE on disk against its latest committed version (HEAD:FILE); equivalent to --old HEAD:FILE --new FILE"),
        )
        .arg(
            Arg::new("output-file")
                .long("output-file")
                .value_name("FILE")
                .help("Sets the output SQL migration file path (default: stdout)"),
        )
        .arg(
            Arg::new("postgresql-version")
                .long("postgresql-version")
                .value_name("VERSION")
                .help("Target PostgreSQL major version (e.g. 17, 18); affects UUID default function"),
        )
        .arg(
            Arg::new("sqlserver-version")
                .long("sqlserver-version")
                .value_name("VERSION")
                .help("Target SQL Server product year (e.g. 2022, 2025); affects the json column type"),
        )
        .arg(
            Arg::new("index-foreign-keys")
                .long("index-foreign-keys")
                .action(ArgAction::SetTrue)
                .help(
                    "Treat an index on each foreign key's referencing columns (unless a key or \
                     index already leads with them) as part of both schemas, matching \
                     'schema-sql-generator --index-foreign-keys'",
                ),
        )
        .arg(
            Arg::new("auto-generate-name")
                .long("auto-generate-name")
                .action(ArgAction::SetTrue)
                .conflicts_with("output-file")
                .help(
                    "Auto-names the output as V{timestamp}[__{description}].sql, alongside the \
                     --file schema (or in the current directory, with --old/--new, unless --output-dir is set)",
                ),
        )
        .arg(
            Arg::new("description")
                .long("description")
                .value_name("TEXT")
                .requires("auto-generate-name")
                .conflicts_with("output-file")
                .help("Optional description used by --auto-generate-name (e.g. 'add users table')"),
        )
        .arg(
            Arg::new("output-dir")
                .long("output-dir")
                .value_name("DIR")
                .requires("auto-generate-name")
                .conflicts_with("output-file")
                .help(
                    "Overrides the output directory for --auto-generate-name (default: alongside --file, \
                     or the current directory with --old/--new); created if missing",
                ),
        )
        .get_matches();

    let file_arg = arguments.get_one::<String>("file");

    let database_type_str = arguments
        .get_one::<String>("database-type")
        .ok_or("--database-type is required")?;
    let ((old_label, old_contents), (new_label, new_contents)) = match file_arg {
        Some(file) => {
            let (old, new) = read_file_against_head(file)?;
            ((format!("HEAD:{}", file), old), (file.clone(), new))
        }
        None => {
            let old_source = arguments
                .get_one::<String>("old")
                .ok_or("--old is required")?;
            let new_source = arguments
                .get_one::<String>("new")
                .ok_or("--new is required")?;
            (
                (old_source.clone(), read_schema_source(old_source)?),
                (new_source.clone(), read_schema_source(new_source)?),
            )
        }
    };

    let database_type = parse_database_type(database_type_str)?;
    let mut old_model = load_schema(&old_label, old_contents)?;
    let mut new_model = load_schema(&new_label, new_contents)?;
    // Both sides, or the diff would add (or drop) every foreign key index.
    if arguments.get_flag("index-foreign-keys") {
        old_model.add_foreign_key_indexes();
        new_model.add_foreign_key_indexes();
    }

    let change_set = diff_models(&old_model, &new_model);

    let target_postgres_version = parse_version(&arguments, "postgresql-version")?;
    let target_sqlserver_version = parse_version(&arguments, "sqlserver-version")?;
    let generator = create_generator_with_versions(
        database_type,
        target_postgres_version,
        target_sqlserver_version,
    );
    let mut output = Vec::new();
    generator
        .generate(&change_set, &new_model, &mut output)
        .map_err(|e| format!("failed to generate migration: {}", e))?;
    let output = normalize_trailing_newline(output);

    if arguments.get_flag("auto-generate-name") {
        let description = arguments
            .get_one::<String>("description")
            .map(String::as_str);
        let output_dir = arguments
            .get_one::<String>("output-dir")
            .map(String::as_str);
        let output_path = generate_migration_path(
            file_arg.map(String::as_str),
            output_dir,
            Utc::now(),
            description,
        );
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create output directory '{}': {}",
                    parent.display(),
                    e
                )
            })?;
        }
        fs::write(&output_path, &output).map_err(|e| {
            format!(
                "failed to write output file '{}': {}",
                output_path.display(),
                e
            )
        })?;
        println!("Wrote migration to {}", output_path.display());
        return Ok(());
    }

    match arguments.get_one::<String>("output-file") {
        Some(output_file) => {
            if let Some(parent) = std::path::Path::new(output_file).parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "failed to create output directory '{}': {}",
                        parent.display(),
                        e
                    )
                })?;
            }
            fs::write(output_file, &output)
                .map_err(|e| format!("failed to write output file '{}': {}", output_file, e))?;
            println!("Wrote migration to {}", output_file);
        }
        None => {
            print!("{}", String::from_utf8_lossy(&output));
        }
    }
    Ok(())
}

/// Parses an optional numeric version flag; absent means `0` ("unspecified"), but a present
/// value that isn't a non-negative integer is an error rather than silently becoming `0`.
fn parse_version(arguments: &clap::ArgMatches, name: &str) -> Result<u32, String> {
    match arguments.get_one::<String>(name) {
        None => Ok(0),
        Some(value) => value
            .trim()
            .parse()
            .map_err(|_| format!("--{} must be a non-negative integer, got '{}'", name, value)),
    }
}

/// Each `SchemaChange` arm ends its statement with a blank separator line, so the last
/// change in the set leaves a trailing blank line at the end of the file. Trim all
/// trailing newlines and add back exactly one, so the output file ends the way a normal
/// text file does.
fn normalize_trailing_newline(output: Vec<u8>) -> Vec<u8> {
    let mut output = output;
    while output.last() == Some(&b'\n') {
        output.pop();
    }
    output.push(b'\n');
    output
}

fn parse_database_type(value: &str) -> Result<DatabaseType, String> {
    match value.to_lowercase().as_str() {
        "postgresql" => Ok(DatabaseType::Postgresql),
        "sqlite" => Ok(DatabaseType::Sqlite),
        "sqlserver" => Ok(DatabaseType::SqlServer),
        other => Err(format!("Unsupported database type: {}", other)),
    }
}

fn load_schema(source: &str, contents: String) -> Result<DatabaseModel, String> {
    let database_model = parse_database_xml(contents.as_str())
        .map_err(|err| format!("failed to parse the schema '{}': {}", source, err))?;

    let errors = database_model.validate();
    if !errors.is_empty() {
        let details: Vec<String> = errors.iter().map(|e| format!("  {}", e)).collect();
        return Err(format!(
            "the schema '{}' is invalid:\n{}",
            source,
            details.join("\n")
        ));
    }

    Ok(database_model)
}

fn diff_models(old_model: &DatabaseModel, new_model: &DatabaseModel) -> ChangeSet {
    let mut change_set = ChangeSet::new();

    let mut schema_names: Vec<Option<&str>> = old_model
        .schemas()
        .iter()
        .map(Schema::schema_name)
        .collect();
    for name in new_model.schemas().iter().map(Schema::schema_name) {
        if !schema_names.contains(&name) {
            schema_names.push(name);
        }
    }

    for schema_name in schema_names {
        let empty_schema = SchemaBuilder::new(schema_name).build();
        let old_schema = find_schema(old_model, schema_name).unwrap_or(&empty_schema);
        let new_schema = find_schema(new_model, schema_name).unwrap_or(&empty_schema);
        for change in SchemaDiffEngine::diff(old_schema, new_schema).changes() {
            change_set.add_change(change.clone());
        }
    }

    change_set
}

fn find_schema<'a>(model: &'a DatabaseModel, schema_name: Option<&str>) -> Option<&'a Schema> {
    model
        .schemas()
        .iter()
        .find(|s| s.schema_name() == schema_name)
}

#[cfg(test)]
mod tests {
    use super::normalize_trailing_newline;

    #[test]
    fn collapses_trailing_blank_lines_to_a_single_newline() {
        let output = b"alter table t add column c integer;\n\n".to_vec();
        assert_eq!(
            normalize_trailing_newline(output),
            b"alter table t add column c integer;\n"
        );
    }

    #[test]
    fn collapses_multiple_trailing_blank_lines() {
        let output = b"alter table t add column c integer;\nGO\n\n\n".to_vec();
        assert_eq!(
            normalize_trailing_newline(output),
            b"alter table t add column c integer;\nGO\n"
        );
    }

    #[test]
    fn adds_a_newline_when_none_is_present() {
        let output = b"alter table t add column c integer;".to_vec();
        assert_eq!(
            normalize_trailing_newline(output),
            b"alter table t add column c integer;\n"
        );
    }

    #[test]
    fn leaves_empty_output_as_a_single_newline() {
        assert_eq!(normalize_trailing_newline(Vec::new()), b"\n");
    }
}
