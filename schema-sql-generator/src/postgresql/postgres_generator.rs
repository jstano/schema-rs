use crate::common::generator_context::GeneratorContext;
use crate::common::sql_generator::{DefaultSqlGenerator, SqlGenerator};
use crate::common::sql_string::escape_sql_literal;
use crate::postgresql::postgres_function_generator::PostgresFunctionGenerator;
use crate::postgresql::postgres_index_generator::PostgresIndexGenerator;
use crate::postgresql::postgres_other_sql_generator::PostgresOtherSqlGenerator;
use crate::postgresql::postgres_procedure_generator::PostgresProcedureGenerator;
use crate::postgresql::postgres_relation_generator::PostgresRelationGenerator;
use crate::postgresql::postgres_table_generator::PostgresTableGenerator;
use crate::postgresql::postgres_trigger_generator::PostgresTriggerGenerator;
use crate::postgresql::postgres_util::qualified_enum_type_name;
use crate::postgresql::postgres_view_generator::PostgresViewGenerator;
use crate::sql_println;

pub struct PostgresGenerator {
    context: GeneratorContext,
    sql_generator: DefaultSqlGenerator,
}

impl PostgresGenerator {
    pub fn new(context: GeneratorContext) -> Self {
        let sql_generator = DefaultSqlGenerator::new(
            context.clone(),
            Box::new(PostgresTableGenerator::new(context.clone())),
            Box::new(PostgresRelationGenerator::new(context.clone())),
            Box::new(PostgresIndexGenerator::new(context.clone())),
            Box::new(PostgresFunctionGenerator::new(context.clone())),
            Box::new(PostgresViewGenerator::new(context.clone())),
            Box::new(PostgresProcedureGenerator::new(context.clone())),
            Box::new(PostgresTriggerGenerator::new(context.clone())),
            Box::new(PostgresOtherSqlGenerator::new(context.clone())),
        );

        Self {
            context: context.clone(),
            sql_generator,
        }
    }

    /// Uuid columns default to `uuidv7()` on every version. Before PostgreSQL 18 a polyfill is
    /// emitted here (uses core `gen_random_uuid()`, so no pgcrypto); from 18 on the built-in is
    /// used. `generate_uuid()` is always emitted as a backwards-compatible alias for `uuidv7()`,
    /// for existing databases and scripts that still reference it.
    fn create_uuid_functions(&self) {
        let separator = self.context.settings().statement_separator().to_string();
        let needs_polyfill = self.context.settings().target_postgres_version() < 18;

        self.context.with_writer(|writer| {
            if needs_polyfill {
                sql_println!(writer, "create or replace function uuidv7() returns uuid language sql volatile parallel safe as $$");
                sql_println!(writer, "   -- The low 6 bytes (48 bits) of the UNIX timestamp in milliseconds replace the first 6 bytes of a random");
                sql_println!(writer, "   -- v4 uuid (which already carries the RFC 4122 variant); byte 6 gets the version nibble 0111 (UUID v7)");
                sql_println!(writer, "   select encode(");
                sql_println!(writer, "      set_byte(");
                sql_println!(writer, "         overlay(");
                sql_println!(writer, "            uuid_send(gen_random_uuid())");
                sql_println!(writer, "            placing substring(int8send(floor(extract(epoch from clock_timestamp()) * 1000)::bigint) from 3)");
                sql_println!(writer, "            from 1 for 6");
                sql_println!(writer, "         ),");
                sql_println!(writer, "         6,");
                sql_println!(writer, "         (get_byte(uuid_send(gen_random_uuid()), 6) & 15) | 112");
                sql_println!(writer, "      ),");
                sql_println!(writer, "      'hex'");
                sql_println!(writer, "   )::uuid;");
                sql_println!(writer, "$${}", separator);
                sql_println!(writer, "");
            }
            sql_println!(writer, "create or replace function generate_uuid() returns uuid language sql volatile parallel safe as $$");
            sql_println!(writer, "   select uuidv7();");
            sql_println!(writer, "$${}", separator);
            sql_println!(writer, "");
        });
    }

    fn create_extensions(&self) {
        let separator = self.context.settings().statement_separator().to_string();
        let check_user = self
            .context
            .settings()
            .extension_check_user()
            .map(|user| format!("'{}'", escape_sql_literal(user)));
        self.context.with_writer(|writer| {
            let notice = "      raise notice 'Could not create extensions, user % does not have permission.', current_user;";
            sql_println!(writer, "do $$");
            sql_println!(writer, "begin");
            match check_user {
                // Both are "trusted" extensions from PostgreSQL 13, so a database owner can
                // create them; only attempting it tells whether this user can.
                None => {
                    sql_println!(writer, "   begin");
                    sql_println!(writer, "      create extension if not exists \"citext\";");
                    sql_println!(writer, "      create extension if not exists \"btree_gist\";");
                    sql_println!(writer, "   exception when insufficient_privilege then");
                    sql_println!(writer, "{}", notice);
                    sql_println!(writer, "   end;");
                }
                Some(user) => {
                    sql_println!(writer, "   if (select usesuper from pg_user where usename = {}) then", user);
                    sql_println!(writer, "      create extension if not exists \"citext\";");
                    sql_println!(writer, "      create extension if not exists \"btree_gist\";");
                    sql_println!(writer, "   else");
                    sql_println!(writer, "{}", notice);
                    sql_println!(writer, "   end if;");
                }
            }
            sql_println!(writer, "end;");
            sql_println!(writer, "$${}", separator);
            sql_println!(writer, "");
        });
    }

    /// Emits `create schema if not exists ...` for every non-default schema the model
    /// declares, so `create table {schema}.{table}` further down doesn't fail against a
    /// schema that was never created (C4). `public` is skipped - Postgres always has it.
    fn create_schemas(&self) {
        let separator = self.context.settings().statement_separator().to_string();
        let database_model = self.context.settings().database_model();

        let mut schema_names: Vec<&str> = database_model
            .schemas()
            .iter()
            .filter_map(|schema| schema.schema_name())
            .filter(|name| !name.eq_ignore_ascii_case("public"))
            .collect();
        schema_names.sort_unstable();
        schema_names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

        if schema_names.is_empty() {
            return;
        }

        self.context.with_writer(|writer| {
            for schema_name in schema_names {
                sql_println!(
                    writer,
                    "create schema if not exists {}{}",
                    schema_name,
                    separator
                );
            }
            sql_println!(writer, "");
        });
    }

    fn create_enum_types(&self) {
        let separator = self.context.settings().statement_separator().to_string();
        let database_model = self.context.settings().database_model();

        for schema in database_model.schemas() {
            for enum_type in schema.enum_types() {
                let enum_type_name =
                    qualified_enum_type_name(schema.schema_name(), enum_type.name());
                let values = enum_type
                    .values()
                    .iter()
                    .map(|v| format!("'{}'", escape_sql_literal(v.code())))
                    .collect::<Vec<_>>()
                    .join(",");

                self.context.with_writer(|writer| {
                    sql_println!(
                        writer,
                        "drop type if exists {} cascade{}",
                        enum_type_name,
                        separator
                    );
                    sql_println!(
                        writer,
                        "create type {} as enum ({}){}",
                        enum_type_name,
                        values,
                        separator
                    );
                    sql_println!(writer, "");
                });
            }
        }
    }
}

impl SqlGenerator for PostgresGenerator {
    fn context(&self) -> &GeneratorContext {
        &self.context
    }

    fn output_header(&self) {
        self.create_schemas();
        self.create_uuid_functions();
        if self.context.settings().emit_postgres_extensions() {
            self.create_extensions();
        }
        self.create_enum_types();
    }

    fn output_tables(&self) {
        self.sql_generator.output_tables();
    }

    fn output_relations(&self) {
        self.sql_generator.output_relations();
    }

    fn output_indexes(&self) {
        self.sql_generator.output_indexes();
    }

    fn output_triggers(&self) {
        self.sql_generator.output_triggers();
    }

    fn output_functions(&self) {
        self.sql_generator.output_functions();
    }

    fn output_views(&self) {
        self.sql_generator.output_views();
    }

    fn output_procedures(&self) {
        self.sql_generator.output_procedures();
    }

    fn output_other_sql_top(&self) {
        self.sql_generator.output_other_sql_top();
    }

    fn output_other_sql_bottom(&self) {
        self.sql_generator.output_other_sql_bottom();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::generate_options::GenerateOptions;
    use crate::common::print_writer::PrintWriter;
    use crate::common::sql_generator_settings::SqlGeneratorSettings;
    use crate::common::sql_writer::SqlWriter;
    use crate::common::test_support::SharedBuffer;
    use schema_model::builder::SchemaBuilder;
    use schema_model::model::database_model::DatabaseModel;
    use schema_model::model::enum_type::{EnumType, EnumValue};
    use schema_model::model::types::{BooleanMode, DatabaseType, ForeignKeyMode};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn make_context_with_version(
        model: DatabaseModel,
        target_postgres_version: u32,
    ) -> (GeneratorContext, SharedBuffer) {
        make_context(model, target_postgres_version, true)
    }

    fn make_context(
        model: DatabaseModel,
        target_postgres_version: u32,
        emit_postgres_extensions: bool,
    ) -> (GeneratorContext, SharedBuffer) {
        let buffer = SharedBuffer::new();
        let mut options = GenerateOptions::new(
            Rc::new(model),
            Rc::new(RefCell::new(PrintWriter::new_auto_flush(Box::new(
                buffer.clone(),
            )))),
        );
        options.target_postgres_version = target_postgres_version;
        options.emit_postgres_extensions = emit_postgres_extensions;
        let settings = SqlGeneratorSettings::new(DatabaseType::Postgresql, &options);
        let writer = SqlWriter::new(options.writer.clone());
        (GeneratorContext::new(settings, writer), buffer)
    }

    #[test]
    fn output_header_includes_uuidv7_polyfill_before_postgres_18() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 17);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("create or replace function uuidv7()"));
        assert!(output.contains("gen_random_uuid()"));
        assert!(output.contains("create or replace function generate_uuid()"));
        assert!(output.contains("select uuidv7();"));
    }

    #[test]
    fn output_header_wraps_builtin_uuidv7_on_postgres_18_and_later() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("create or replace function uuidv7()"));
        assert!(output.contains("create or replace function generate_uuid()"));
        assert!(output.contains("select uuidv7();"));
    }

    #[test]
    fn output_header_renders_enum_types_when_present() {
        let enum_type = EnumType::new(
            "status_type",
            vec![
                EnumValue::new("ACTIVE", Some("A".to_string())),
                EnumValue::new("INACTIVE", Some("I".to_string())),
            ],
        );
        let schema = SchemaBuilder::new(None::<&str>)
            .add_enum_type(enum_type)
            .build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("create type status_type as enum ('A','I')"));
    }

    #[test]
    fn output_header_omits_enum_ddl_when_no_enums_defined() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("create type"));
    }

    #[test]
    fn output_header_creates_non_default_schemas() {
        let default_schema = SchemaBuilder::new(None::<&str>).build();
        let app_schema = SchemaBuilder::new(Some("app")).build();
        let model = DatabaseModel::new(
            BooleanMode::Native,
            ForeignKeyMode::Relations,
            vec![default_schema, app_schema],
        );
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("create schema if not exists app;"));
    }

    #[test]
    fn output_header_never_creates_the_public_schema() {
        // `public` always exists in Postgres; emitting `create schema if not exists public`
        // is harmless but noisy, so it's skipped.
        let schema = SchemaBuilder::new(Some("public")).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("create schema"));
    }

    #[test]
    fn output_header_omits_schema_creation_when_only_default_schema_present() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("create schema"));
    }

    #[test]
    fn output_header_includes_extensions_block_by_default() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("create extension if not exists \"citext\""));
        assert!(output.contains("create extension if not exists \"btree_gist\""));
    }

    #[test]
    fn output_header_omits_pgcrypto_before_postgres_18() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 17);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("pgcrypto"));
    }

    #[test]
    fn output_header_omits_pgcrypto_on_postgres_18_and_later() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("pgcrypto"));
    }

    #[test]
    fn output_header_omits_extensions_block_when_disabled() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context(model, 18, false);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(!output.contains("create extension"));
    }

    #[test]
    fn output_header_attempts_extensions_and_tolerates_a_lack_of_privilege() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("exception when insufficient_privilege then"));
        assert!(
            !output.contains("usesuper"),
            "should not require a superuser by default"
        );
    }

    #[test]
    fn output_header_checks_configured_extension_user() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let buffer = SharedBuffer::new();
        let mut options = GenerateOptions::new(
            Rc::new(model),
            Rc::new(RefCell::new(PrintWriter::new_auto_flush(Box::new(
                buffer.clone(),
            )))),
        );
        options.target_postgres_version = 18;
        options.extension_check_user = Some("schema_admin".to_string());
        let settings = SqlGeneratorSettings::new(DatabaseType::Postgresql, &options);
        let writer = SqlWriter::new(options.writer.clone());
        let ctx = GeneratorContext::new(settings, writer);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("where usename = 'schema_admin'"));
        assert!(!output.contains("CURRENT_USER)"));
    }

    #[test]
    fn output_header_escapes_single_quote_in_configured_extension_user() {
        // Regression test: an unescaped embedded quote would break the generated SQL
        // string literal (or worse, let the value's content escape it).
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let buffer = SharedBuffer::new();
        let mut options = GenerateOptions::new(
            Rc::new(model),
            Rc::new(RefCell::new(PrintWriter::new_auto_flush(Box::new(
                buffer.clone(),
            )))),
        );
        options.target_postgres_version = 18;
        options.extension_check_user = Some("o'brien".to_string());
        let settings = SqlGeneratorSettings::new(DatabaseType::Postgresql, &options);
        let writer = SqlWriter::new(options.writer.clone());
        let ctx = GeneratorContext::new(settings, writer);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("where usename = 'o''brien'"));
    }

    #[test]
    fn output_header_escapes_single_quote_in_enum_value_code() {
        // Regression test: an unescaped embedded quote in an enum value's code would
        // break the generated `create type ... as enum (...)` statement.
        let enum_type = EnumType::new(
            "status_type",
            vec![EnumValue::new("PRIME", Some("O'Brien".to_string()))],
        );
        let schema = SchemaBuilder::new(None::<&str>)
            .add_enum_type(enum_type)
            .build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, buffer) = make_context_with_version(model, 18);

        let generator = PostgresGenerator::new(ctx);
        generator.output_header();

        let output = buffer.contents();
        assert!(output.contains("create type status_type as enum ('O''Brien')"));
    }

    #[test]
    fn output_header_qualifies_enum_types_with_their_schema() {
        // M4: two schemas declaring a same-named enum must not collide (an unqualified
        // `drop type ... cascade` in the second would remove the first).
        let default_schema = SchemaBuilder::new(None::<&str>)
            .add_enum_type(EnumType::new(
                "StatusType",
                vec![EnumValue::new("A", None::<String>)],
            ))
            .build();
        let app = SchemaBuilder::new(Some("app"))
            .add_enum_type(EnumType::new(
                "StatusType",
                vec![EnumValue::new("B", None::<String>)],
            ))
            .build();
        let model = DatabaseModel::new(
            BooleanMode::Native,
            ForeignKeyMode::Relations,
            vec![default_schema, app],
        );
        let (ctx, buffer) = make_context_with_version(model, 18);

        PostgresGenerator::new(ctx).output_header();

        let output = buffer.contents();
        assert!(output.contains("drop type if exists status_type cascade"));
        assert!(output.contains("create type status_type as enum ('A')"));
        assert!(output.contains("drop type if exists app.status_type cascade"));
        assert!(output.contains("create type app.status_type as enum ('B')"));
    }
}
