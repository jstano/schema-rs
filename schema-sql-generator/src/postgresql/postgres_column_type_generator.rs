use crate::common::column_type_generator::ColumnTypeGenerator;
use crate::common::generator_context::GeneratorContext;
use crate::postgresql::postgres_util::qualified_enum_type_name;
use schema_model::model::column::Column;
use schema_model::model::column_type::ColumnType;
use schema_model::model::schema::Schema;

pub struct PostgresColumnTypeGenerator {
    context: GeneratorContext,
}

impl PostgresColumnTypeGenerator {
    pub fn new(context: GeneratorContext) -> Self {
        Self { context }
    }
}

impl ColumnTypeGenerator for PostgresColumnTypeGenerator {
    fn context(&self) -> &GeneratorContext {
        &self.context
    }

    fn sequence_sql(&self) -> String {
        "serial".to_string()
    }

    fn long_sequence_sql(&self) -> String {
        "bigserial".to_string()
    }

    fn byte_sql(&self) -> String {
        "smallint".to_string()
    }

    fn text_sql(&self, column: &Column) -> String {
        let database_model = self.context.settings().database_model();
        let schema = database_model.find_schema(column.schema_name());
        if !schema.case_sensitive_text() {
            return "citext".to_string();
        }
        "text".to_string()
    }

    fn citext_sql(&self) -> String {
        "citext".to_string()
    }

    fn cstext_sql(&self) -> String {
        "text".to_string()
    }

    fn timestamp_tz_sql(&self) -> String {
        "timestamptz".to_string()
    }

    fn binary_sql(&self, _column: &Column) -> String {
        "bytea".to_string()
    }

    fn uuid_default_value_sql(&self, _schema: &Schema) -> String {
        "uuidv7()".to_string()
    }

    fn array_sql(&self, column: &Column) -> String {
        let element_type_name = column.element_type().unwrap_or_else(|| {
            panic!(
                "Array column '{}' is missing an elementType.",
                column.name()
            )
        });
        let element_type = ColumnType::from_type_name(element_type_name).unwrap_or_else(|e| {
            panic!(
                "Array column '{}' has an invalid elementType: {}",
                column.name(),
                e
            )
        });

        match element_type {
            ColumnType::Byte => self.byte_sql() + "[]",
            ColumnType::Short => self.short_sql() + "[]",
            ColumnType::Int => self.int_sql() + "[]",
            ColumnType::Long => self.long_sql() + "[]",
            ColumnType::Decimal => self.decimal_sql(column) + "[]",
            ColumnType::Char => self.char_sql(column) + "[]",
            ColumnType::Varchar => self.varchar_sql(column) + "[]",
            ColumnType::Text => self.text_sql(column) + "[]",
            other => panic!("Unsupported array element type: {:?}", other),
        }
    }

    fn varchar_sql(&self, _column: &Column) -> String {
        "text".to_string()
    }

    fn uuid_sql(&self, _column: &Column) -> String {
        "uuid".to_string()
    }

    fn json_sql(&self, _column: &Column) -> String {
        "jsonb".to_string()
    }

    fn enum_sql(&self, column: &Column) -> String {
        let enum_type_name = column.enum_type().unwrap();
        let database_model = self.context().settings().database_model();
        // Qualify with the schema that *owns* the enum, which for a shared database-level
        // enum is not the column's own schema (M4/M5).
        let owner = database_model
            .resolve_enum_type(column.schema_name(), enum_type_name)
            .and_then(|(owner, _)| owner);

        qualified_enum_type_name(owner, enum_type_name)
    }

    fn native_boolean_sql(&self) -> String {
        "boolean".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::generate_options::GenerateOptions;
    use crate::common::generator_context::GeneratorContext;
    use crate::common::print_writer::PrintWriter;
    use crate::common::sql_generator_settings::SqlGeneratorSettings;
    use crate::common::sql_writer::SqlWriter;
    use schema_model::builder::{ColumnBuilder, SchemaBuilder, TableBuilder};
    use schema_model::model::database_model::DatabaseModel;
    use schema_model::model::types::{BooleanMode, DatabaseType, ForeignKeyMode};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn make_context(model: DatabaseModel) -> (GeneratorContext, TableBuilder) {
        let table = TableBuilder::new(None::<&str>, "test");
        let options = GenerateOptions::new(
            Rc::new(model),
            Rc::new(RefCell::new(PrintWriter::new(Box::new(Vec::<u8>::new())))),
        );
        let settings = SqlGeneratorSettings::new(DatabaseType::Postgresql, &options);
        let writer = SqlWriter::new(options.writer.clone());
        let ctx = GeneratorContext::new(settings, writer);
        (ctx, table)
    }

    fn make_model_default() -> DatabaseModel {
        let schema = SchemaBuilder::new(None::<&str>).build();
        DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema])
    }

    fn assert_type(column_type: ColumnType, expected: &str) {
        let model = make_model_default();
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();
        let col = ColumnBuilder::new(None::<&str>, "col", column_type).build();
        assert_eq!(generator.column_type_sql(&table, &col), expected);
    }

    fn assert_type_with_length(column_type: ColumnType, length: i32, expected: &str) {
        let model = make_model_default();
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();
        let col = ColumnBuilder::new(None::<&str>, "col", column_type)
            .length(length)
            .build();
        assert_eq!(generator.column_type_sql(&table, &col), expected);
    }

    #[test]
    fn sequence_types() {
        assert_type(ColumnType::Sequence, "serial");
        assert_type(ColumnType::LongSequence, "bigserial");
    }

    #[test]
    fn numeric_types() {
        assert_type(ColumnType::Byte, "smallint");
        assert_type(ColumnType::Short, "smallint");
        assert_type(ColumnType::Int, "integer");
        assert_type(ColumnType::Long, "bigint");
        assert_type(ColumnType::Float, "real");
        assert_type(ColumnType::Double, "double precision");
        assert_type(ColumnType::Decimal, "decimal");
    }

    #[test]
    fn temporal_types() {
        assert_type(ColumnType::Date, "date");
        assert_type(ColumnType::DateTime, "timestamp");
        assert_type(ColumnType::Time, "time");
        assert_type(ColumnType::Timestamp, "timestamp");
        assert_type(ColumnType::TimestampTz, "timestamptz");
    }

    #[test]
    fn text_types_case_sensitive_schema() {
        assert_type(ColumnType::Varchar, "text");
        assert_type(ColumnType::Text, "text");
        assert_type(ColumnType::CiText, "citext");
        assert_type(ColumnType::CsText, "text");
        assert_type_with_length(ColumnType::Char, 1, "char(1)");
        assert_type(ColumnType::Json, "jsonb");
        assert_type(ColumnType::Uuid, "uuid");
    }

    #[test]
    fn uuid_default_is_uuidv7() {
        let schema = SchemaBuilder::new(None::<&str>).build();
        let model = DatabaseModel::new(
            BooleanMode::Native,
            ForeignKeyMode::Relations,
            vec![schema.clone()],
        );
        let (ctx, _) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        assert_eq!(generator.uuid_default_value_sql(&schema), "uuidv7()");
    }

    #[test]
    fn text_type_case_insensitive_schema_returns_citext() {
        let schema = SchemaBuilder::new(None::<&str>)
            .case_sensitive_text(false)
            .build();
        let model =
            DatabaseModel::new(BooleanMode::Native, ForeignKeyMode::Relations, vec![schema]);
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();
        let col = ColumnBuilder::new(None::<&str>, "col", ColumnType::Text).build();
        assert_eq!(generator.column_type_sql(&table, &col), "citext");
    }

    #[test]
    fn other_types() {
        assert_type(ColumnType::Boolean, "boolean");
        assert_type(ColumnType::Binary, "bytea");
    }

    #[test]
    fn array_type_uses_element_type() {
        let model = make_model_default();
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();
        let col = ColumnBuilder::new(None::<&str>, "col", ColumnType::Array)
            .element_type(Some("int".to_string()))
            .build();
        assert_eq!(generator.column_type_sql(&table, &col), "integer[]");
    }

    #[test]
    #[should_panic(expected = "missing an elementType")]
    fn array_type_without_element_type_panics() {
        let model = make_model_default();
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();
        let col = ColumnBuilder::new(None::<&str>, "col", ColumnType::Array).build();
        generator.column_type_sql(&table, &col);
    }

    #[test]
    fn enum_sql_qualifies_with_the_schema_that_owns_the_enum() {
        use schema_model::model::enum_type::EnumType;

        let default_schema = SchemaBuilder::new(None::<&str>)
            .add_enum_type(EnumType::new("SharedType", Vec::new()))
            .build();
        let app = SchemaBuilder::new(Some("app"))
            .add_enum_type(EnumType::new("LocalType", Vec::new()))
            .build();
        let model = DatabaseModel::new(
            BooleanMode::Native,
            ForeignKeyMode::Relations,
            vec![default_schema, app],
        );
        let (ctx, table_builder) = make_context(model);
        let generator = PostgresColumnTypeGenerator::new(ctx);
        let table = table_builder.build();

        let local = ColumnBuilder::new(Some("app"), "c", ColumnType::Enum)
            .enum_type(Some("LocalType".to_string()))
            .build();
        // A database-level enum used from inside a named schema is owned by the default
        // schema, so it stays unqualified (M5) rather than being qualified with `app`.
        let shared = ColumnBuilder::new(Some("app"), "c", ColumnType::Enum)
            .enum_type(Some("SharedType".to_string()))
            .build();
        assert_eq!(generator.column_type_sql(&table, &local), "app.local_type");
        assert_eq!(generator.column_type_sql(&table, &shared), "shared_type");
    }
}
