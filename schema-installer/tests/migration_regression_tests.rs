//! Applies generated install scripts and migrations to real database servers.

use schema_diff::SchemaDiffEngine;
use schema_installer::{
    DirectoryMigrationSource, Migrator, SchemaInstallerConfig, SchemaInstallerConfigBuilder,
};
use schema_migration_generator::create_generator;
use schema_model::model::database_model::DatabaseModel;
use schema_model::model::types::{DatabaseType, ForeignKeyMode};
use schema_parser::xml_parser::parse_database_xml;
use schema_sql_generator::common::generate_options::GenerateOptions;
use schema_sql_generator::common::generator_type::GeneratorType;
use schema_sql_generator::common::output_mode::OutputMode;
use schema_sql_generator::common::print_writer::PrintWriter;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::mssql_server::MssqlServer;
use testcontainers_modules::postgres::Postgres;

#[derive(Clone, Default)]
struct Buffer(Rc<RefCell<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn model(body: &str) -> DatabaseModel {
    parse_database_xml(&format!(
        "<database xmlns=\"http://stano.com/database\">{body}</database>"
    ))
    .expect("valid schema")
}

fn install_sql(body: &str, generator: GeneratorType, mode: ForeignKeyMode) -> String {
    let database_model = model(body);
    let buffer = Buffer::default();
    let writer = Rc::new(RefCell::new(PrintWriter::new(Box::new(buffer.clone()))));
    let options = GenerateOptions {
        boolean_mode: database_model.boolean_mode(),
        database_model: Rc::new(database_model),
        writer: writer.clone(),
        foreign_key_mode: mode,
        output_mode: OutputMode::All,
        target_postgres_version: 17,
        emit_postgres_extensions: true,
        extension_check_user: None,
        target_sqlserver_version: 0,
        index_foreign_keys: false,
    };
    generator.generate(options);
    writer.borrow_mut().flush();
    String::from_utf8(buffer.0.borrow().clone()).expect("utf-8")
}

fn migration_sql(old: &str, new: &str, database_type: DatabaseType) -> String {
    migration_sql_with_mode(old, new, database_type, "")
}

/// `attributes` are those of the `<database>` element of both versions.
fn migration_sql_with_mode(
    old: &str,
    new: &str,
    database_type: DatabaseType,
    attributes: &str,
) -> String {
    let parse = |body: &str| {
        parse_database_xml(&format!(
            "<database xmlns=\"http://stano.com/database\"{attributes}>{body}</database>"
        ))
        .expect("valid schema")
    };
    let (old, new) = (parse(old), parse(new));
    let change_set = SchemaDiffEngine::diff_models(&old, &new);
    let mut sql = Vec::new();
    create_generator(database_type)
        .generate(&change_set, &new, &mut sql)
        .expect("migration");
    String::from_utf8(sql).expect("utf-8")
}

/// Applies scripts in turn, as successive versioned migrations of one database.
struct Database {
    config: SchemaInstallerConfig,
    directory: tempfile::TempDir,
    version: u32,
}

impl Database {
    fn new(generator: GeneratorType, connection_string: String) -> Self {
        Self {
            config: SchemaInstallerConfigBuilder::new()
                .database_type(generator)
                .connection_string(connection_string)
                .build()
                .expect("valid config"),
            directory: tempfile::tempdir().expect("temp dir"),
            version: 0,
        }
    }

    async fn apply(&mut self, sql: &str) -> Result<(), String> {
        self.version += 1;
        let path = self
            .directory
            .path()
            .join(format!("V{}__step.sql", self.version));
        std::fs::write(&path, sql).expect("write script");
        let source = Box::new(DirectoryMigrationSource {
            path: self.directory.path().to_path_buf(),
        });
        let result = Migrator::migrate(&self.config, source)
            .await
            .map_err(|e| e.to_string());
        if result.is_err() {
            // Leave the failed script out of the next run.
            std::fs::remove_file(path).expect("remove script");
        }
        result.map(|_| ())
    }
}

async fn postgres() -> (ContainerAsync<Postgres>, u16) {
    let container = Postgres::default()
        .with_tag("16")
        .start()
        .await
        .expect("postgres container should start");
    let port = container.get_host_port_ipv4(5432).await.expect("port");
    (container, port)
}

async fn sql_server() -> (ContainerAsync<MssqlServer>, String) {
    let container = MssqlServer::default()
        .with_accept_eula()
        .start()
        .await
        .expect("mssql container should start");
    let port = container.get_host_port_ipv4(1433).await.expect("port");
    let connection_string = format!(
        "Server=localhost,{port};Database=master;User Id=sa;Password=yourStrong(!)Password;TrustServerCertificate=true;"
    );
    (container, connection_string)
}

const ID: &str = "<column name=\"id\" type=\"int\" required=\"true\"/>";

fn table_referencing(name: &str, column: &str, parent: &str) -> String {
    format!(
        "<table name=\"{name}\"><columns>{ID}<column name=\"{column}\" type=\"int\"/></columns>\
         <keys><primary><column name=\"id\"/></primary></keys><relations>\
         <relation src=\"{column}\" table=\"{parent}\" column=\"id\" type=\"enforce\"/>\
         </relations></table>"
    )
}

/// Two tables that reference each other, so neither can be dropped first.
async fn drops_related_tables(mut database: Database, database_type: DatabaseType) {
    let keep = format!("<table name=\"keep\"><columns>{ID}</columns></table>");
    let v1 = format!(
        "{keep}{}{}",
        table_referencing("account", "invoice_id", "invoice"),
        table_referencing("invoice", "account_id", "account")
    );
    let generator = match database_type {
        DatabaseType::SqlServer => GeneratorType::SqlServer,
        _ => GeneratorType::Postgresql,
    };
    database
        .apply(&install_sql(&v1, generator, ForeignKeyMode::Relations))
        .await
        .expect("install");
    let migration = migration_sql(&v1, &keep, database_type);

    database.apply(&migration).await.expect(&migration);
    database.apply(&migration).await.expect("a second run");
}

#[tokio::test]
async fn test_postgres_drops_related_tables() {
    let (_container, port) = postgres().await;
    let database = Database::new(
        GeneratorType::Postgresql,
        format!("postgres://postgres:postgres@localhost:{port}/postgres"),
    );

    drops_related_tables(database, DatabaseType::Postgresql).await;
}

#[tokio::test]
async fn test_postgres_installs_citext_as_database_owner() {
    let (_container, port) = postgres().await;
    let admin = sqlx::PgPool::connect(&format!(
        "postgres://postgres:postgres@localhost:{port}/postgres"
    ))
    .await
    .expect("connect");
    for statement in [
        "create role owner login password 'owner'",
        "create database owned owner owner",
    ] {
        sqlx::query(statement)
            .execute(&admin)
            .await
            .expect(statement);
    }
    let mut database = Database::new(
        GeneratorType::Postgresql,
        format!("postgres://owner:owner@localhost:{port}/owned"),
    );
    let schema =
        "<table name=\"t\"><columns><column name=\"code\" type=\"citext\"/></columns></table>";

    database
        .apply(&install_sql(
            schema,
            GeneratorType::Postgresql,
            ForeignKeyMode::Relations,
        ))
        .await
        .expect("a database owner can install citext");
}

fn table(name: &str, columns: &str, rest: &str) -> String {
    format!(
        "<table name=\"{name}\"><columns>{ID}{columns}</columns>\
         <keys><primary><column name=\"id\"/></primary></keys>{rest}</table>"
    )
}

fn int(name: &str) -> String {
    format!("<column name=\"{name}\" type=\"int\"/>")
}

fn relation(column: &str, parent: &str) -> String {
    format!(
        "<relations><relation src=\"{column}\" table=\"{parent}\" column=\"id\" \
         type=\"enforce\"/></relations>"
    )
}

impl Database {
    /// Installs `old`, then applies the migration to `new` twice.
    async fn migrate(&mut self, old: &str, new: &str, database_type: DatabaseType, mode: &str) {
        let (generator, foreign_key_mode) = (
            self.config.database_type,
            match mode {
                "triggers" => ForeignKeyMode::Triggers,
                "none" => ForeignKeyMode::None,
                _ => ForeignKeyMode::Relations,
            },
        );
        self.apply(&install_sql(old, generator, foreign_key_mode))
            .await
            .expect("install");
        let attributes = if mode.is_empty() {
            String::new()
        } else {
            format!(" foreignKeyMode=\"{mode}\"")
        };
        let migration = migration_sql_with_mode(old, new, database_type, &attributes);
        self.apply(&migration).await.expect(&migration);
        self.apply(&migration).await.expect("a second run");
    }
}

/// A new schema with tables, a view and an enum in it, a relation across schemas, and a
/// column added to only one of two same-named tables.
fn schema_versions() -> (String, String) {
    let orders = table("orders", "", "");
    let v1 = format!("{orders}<schema name=\"sales\">{orders}</schema>");
    let state = "<enum name=\"state\"><value name=\"A\" code=\"A\"/></enum>";
    let v2 = format!(
        "{orders}<schema name=\"sales\">{}</schema><schema name=\"audit\">{state}{}\
         <view name=\"notes\">select note from sales.orders</view></schema>",
        table("orders", &int("note"), ""),
        table(
            "log",
            &format!(
                "{}<column name=\"state\" type=\"enum\" enumType=\"state\"/>",
                int("order_id")
            ),
            &relation("order_id", "sales.orders")
        ),
    );
    (v1, v2)
}

async fn enforces_relations_by_trigger(mut database: Database, database_type: DatabaseType) {
    let parent = table("p", "", "");
    let child = table("c", &int("pid"), &relation("pid", "p"));
    let both = format!("{parent}{child}");

    database
        .migrate(&parent, &both, database_type, "triggers")
        .await;

    database
        .apply("insert into c (id, pid) values (1, 99);")
        .await
        .expect_err("an orphan should be refused");
    database
        .apply("insert into p (id) values (1); insert into c (id, pid) values (1, 1);")
        .await
        .expect("rows with a parent");
    database
        .apply("delete from p;")
        .await
        .expect_err("a referenced row should stay");

    // Removing the relation removes the triggers.
    let unrelated = format!("{parent}{}", table("c", &int("pid"), ""));
    let migration = migration_sql_with_mode(
        &both,
        &unrelated,
        database_type,
        " foreignKeyMode=\"triggers\"",
    );
    database.apply(&migration).await.expect(&migration);
    database
        .apply("insert into c (id, pid) values (2, 99); delete from p;")
        .await
        .expect("nothing is enforced any more");
}

async fn adds_no_foreign_key_in_none_mode(mut database: Database, database_type: DatabaseType) {
    let parent = table("p", "", "");
    let both = format!("{parent}{}", table("c", &int("pid"), &relation("pid", "p")));

    database
        .migrate(&parent, &both, database_type, "none")
        .await;

    database
        .apply("insert into c (id, pid) values (1, 99);")
        .await
        .expect("nothing is enforced");
}

async fn postgres_database(container_port: u16) -> Database {
    Database::new(
        GeneratorType::Postgresql,
        format!("postgres://postgres:postgres@localhost:{container_port}/postgres"),
    )
}

#[tokio::test]
async fn test_postgres_migrates_named_schemas() {
    let (_container, port) = postgres().await;
    let mut database = postgres_database(port).await;
    let (v1, v2) = schema_versions();

    database
        .migrate(&v1, &v2, DatabaseType::Postgresql, "")
        .await;

    database
        .apply("select note from sales.orders; select note from audit.notes;")
        .await
        .expect("changes are in their schemas");
    database
        .apply("select note from public.orders;")
        .await
        .expect_err("the default schema's table is untouched");
}

#[tokio::test]
async fn test_postgres_enforces_migrated_relations_by_trigger() {
    let (_container, port) = postgres().await;
    enforces_relations_by_trigger(postgres_database(port).await, DatabaseType::Postgresql).await;
}

#[tokio::test]
async fn test_postgres_adds_no_foreign_key_in_none_mode() {
    let (_container, port) = postgres().await;
    adds_no_foreign_key_in_none_mode(postgres_database(port).await, DatabaseType::Postgresql).await;
}

/// `sale` rows are summed into `total`, when `aggregated`.
fn aggregation_schema(aggregated: bool) -> String {
    let aggregations = if aggregated {
        "<aggregations><aggregate destinationTable=\"total\" dateColumn=\"sold\" \
         timestampColumn=\"updated\" frequency=\"daily\">\
         <sum sourceColumn=\"amount\" destinationColumn=\"amount\"/>\
         <group><column source=\"shop\" destination=\"shop\"/></group>\
         </aggregate></aggregations>"
    } else {
        ""
    };
    format!(
        "<table name=\"sale\"><columns><column name=\"shop\" type=\"int\"/>\
         <column name=\"sold\" type=\"date\"/><column name=\"amount\" type=\"int\"/></columns>\
         {aggregations}</table><table name=\"total\"><columns>\
         <column name=\"shop\" type=\"int\" required=\"true\"/>\
         <column name=\"sold\" type=\"date\" required=\"true\"/>\
         <column name=\"amount\" type=\"int\"/><column name=\"updated\" type=\"datetime\"/>\
         </columns><keys><primary><column name=\"shop\"/><column name=\"sold\"/></primary></keys>\
         </table>"
    )
}

async fn migrates_aggregations(mut database: Database, database_type: DatabaseType) {
    database
        .migrate(
            &aggregation_schema(false),
            &aggregation_schema(true),
            database_type,
            "",
        )
        .await;
    database
        .apply("insert into sale values (1, '2026-01-01', 5);")
        .await
        .expect("insert");
    let total_is = |total: i32| match database_type {
        DatabaseType::SqlServer => {
            format!("if (select sum(amount) from total) <> {total} throw 50000, 'wrong total', 1;")
        }
        _ => format!(
            "do $$ begin if (select sum(amount) from total) <> {total} then \
             raise exception 'wrong total'; end if; end $$;"
        ),
    };
    database
        .apply(&total_is(5))
        .await
        .expect("the row is totalled");

    let migration = migration_sql(
        &aggregation_schema(true),
        &aggregation_schema(false),
        database_type,
    );
    database.apply(&migration).await.expect(&migration);
    database
        .apply("insert into sale values (2, '2026-01-01', 5);")
        .await
        .expect("insert");
    database
        .apply(&total_is(5))
        .await
        .expect("no longer totalled");
}

#[tokio::test]
async fn test_postgres_migrates_aggregations() {
    let (_container, port) = postgres().await;
    migrates_aggregations(postgres_database(port).await, DatabaseType::Postgresql).await;
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_migrates_aggregations() {
    let (_container, connection_string) = sql_server().await;
    let database = Database::new(GeneratorType::SqlServer, connection_string);

    migrates_aggregations(database, DatabaseType::SqlServer).await;
}

// Ignored like the other SQL Server tests: the image needs x86_64, or Rosetta on Apple Silicon.

#[tokio::test]
#[ignore]
async fn test_sqlserver_drops_related_tables() {
    let (_container, connection_string) = sql_server().await;
    let database = Database::new(GeneratorType::SqlServer, connection_string);

    drops_related_tables(database, DatabaseType::SqlServer).await;
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_reports_uniqueidentifier_key_on_refused_delete() {
    let (_container, connection_string) = sql_server().await;
    let mut database = Database::new(GeneratorType::SqlServer, connection_string);
    let schema = "<table name=\"p\"><columns><column name=\"id\" type=\"uuid\" required=\"true\"/>\
        </columns><keys><primary><column name=\"id\"/></primary></keys></table>\
        <table name=\"c\"><columns><column name=\"pid\" type=\"uuid\"/></columns><relations>\
        <relation src=\"pid\" table=\"p\" column=\"id\" type=\"enforce\"/></relations></table>";
    database
        .apply(&install_sql(
            schema,
            GeneratorType::SqlServer,
            ForeignKeyMode::Triggers,
        ))
        .await
        .expect("install");
    database
        .apply(
            "insert into dbo.p (id) values ('6F9619FF-8B86-D011-B42D-00C04FC964FF');\ngo\n\
             insert into dbo.c (pid) select id from dbo.p;\ngo\n",
        )
        .await
        .expect("rows");

    let error = database
        .apply("delete from dbo.p;\ngo\n")
        .await
        .expect_err("the delete should be refused");

    assert!(error.contains("cannot be deleted"), "{error}");
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_migrates_named_schemas() {
    let (_container, connection_string) = sql_server().await;
    let mut database = Database::new(GeneratorType::SqlServer, connection_string);
    let (v1, v2) = schema_versions();

    database
        .migrate(&v1, &v2, DatabaseType::SqlServer, "")
        .await;

    database
        .apply("select note from sales.orders;\ngo\nselect note from audit.notes;")
        .await
        .expect("changes are in their schemas");
    database
        .apply("select note from dbo.orders;")
        .await
        .expect_err("the default schema's table is untouched");

    // Altering a foreign key column outside dbo.
    let retyped = v2.replace(
        "<column name=\"order_id\" type=\"int\"/>",
        "<column name=\"order_id\" type=\"long\"/>",
    );
    let retyped = retyped.replace(
        "<schema name=\"sales\"><table name=\"orders\"><columns><column name=\"id\" type=\"int\"",
        "<schema name=\"sales\"><table name=\"orders\"><columns><column name=\"id\" type=\"long\"",
    );
    let migration = migration_sql(&v2, &retyped, DatabaseType::SqlServer);
    database.apply(&migration).await.expect(&migration);
    database
        .apply("insert into audit.log (id, order_id) values (1, 99);")
        .await
        .expect_err("the foreign key is back");
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_enforces_migrated_relations_by_trigger() {
    let (_container, connection_string) = sql_server().await;
    let database = Database::new(GeneratorType::SqlServer, connection_string);

    enforces_relations_by_trigger(database, DatabaseType::SqlServer).await;
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_adds_no_foreign_key_in_none_mode() {
    let (_container, connection_string) = sql_server().await;
    let database = Database::new(GeneratorType::SqlServer, connection_string);

    adds_no_foreign_key_in_none_mode(database, DatabaseType::SqlServer).await;
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_functions_and_procedures_can_be_run_again() {
    let (_container, connection_string) = sql_server().await;
    let mut database = Database::new(GeneratorType::SqlServer, connection_string);
    let routines = "<function name=\"f1\"><sql databaseType=\"sqlserver\">\
        create function dbo.f1() returns int as begin return 1 end</sql></function>\
        <function name=\"f2\"><sql databaseType=\"sqlserver\">\
        create function dbo.f2() returns table as return (select 'x' as x)</sql></function>\
        <procedure name=\"p1\"><sql databaseType=\"sqlserver\">\
        create procedure dbo.p1 as select 1</sql></procedure>";
    let install = install_sql(
        routines,
        GeneratorType::SqlServer,
        ForeignKeyMode::Relations,
    );
    database.apply(&install).await.expect(&install);
    database
        .apply(&format!("{install}\n-- again"))
        .await
        .expect("a reinstall");

    let migration = migration_sql("", routines, DatabaseType::SqlServer);
    database.apply(&migration).await.expect(&migration);
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_keeps_key_options() {
    let (_container, connection_string) = sql_server().await;
    let mut database = Database::new(GeneratorType::SqlServer, connection_string);
    let columns = format!("{}{}", int("a"), int("b"));
    let plain = format!("<table name=\"t\"><columns>{ID}{columns}</columns></table>");
    let keyed = |compress: bool| {
        format!(
            "<table name=\"t\"><columns>{ID}{columns}</columns><keys>\
             <primary><column name=\"id\"/></primary>\
             <index compress=\"{compress}\" include=\"b\"><column name=\"a\"/></index>\
             </keys></table>"
        )
    };
    let compressed = |count: u8| {
        format!(
            "if (select count(*) from sys.partitions where object_id = object_id('t') \
             and data_compression_desc = 'PAGE') <> {count} throw 50000, 'compression', 1;"
        )
    };

    database
        .migrate(&plain, &keyed(true), DatabaseType::SqlServer, "")
        .await;
    database.apply(&compressed(1)).await.expect("compressed");
    database
        .apply(
            "if not exists (select 1 from sys.index_columns where object_id = object_id('t') \
             and is_included_column = 1) throw 50000, 'include', 1;",
        )
        .await
        .expect("included column");

    let migration = migration_sql(&keyed(true), &keyed(false), DatabaseType::SqlServer);
    database.apply(&migration).await.expect(&migration);
    database.apply(&compressed(0)).await.expect("uncompressed");
}

#[tokio::test]
#[ignore]
async fn test_sqlserver_keeps_percent_in_delete_message() {
    let (_container, connection_string) = sql_server().await;
    let mut database = Database::new(GeneratorType::SqlServer, connection_string);
    let id = "<column name=\"id\" type=\"varchar\" length=\"20\" required=\"true\"/>";
    let schema = format!(
        "<table name=\"p\"><columns>{id}</columns><keys><primary><column name=\"id\"/></primary>\
         </keys></table><table name=\"c\"><columns><column name=\"pid\" type=\"varchar\" \
         length=\"20\"/></columns>{}</table>",
        relation("pid", "p")
    );
    database
        .apply(&install_sql(
            &schema,
            GeneratorType::SqlServer,
            ForeignKeyMode::Triggers,
        ))
        .await
        .expect("install");
    database
        .apply("insert into p values ('50%sure'); insert into c values ('50%sure');")
        .await
        .expect("rows");

    let error = database
        .apply("delete from p;")
        .await
        .expect_err("the delete should be refused");

    assert!(error.contains("50%sure cannot"), "{error}");
}

#[tokio::test]
async fn test_sqlite_migrates_named_schemas() {
    let directory = tempfile::tempdir().expect("temp dir");
    let mut database = Database::new(
        GeneratorType::Sqlite,
        format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("test.db").display()
        ),
    );
    let columns = format!("{}{}", int("note"), int("a"));
    let index = "<keys><index><column name=\"a\"/></index></keys>";
    let v1 = format!(
        "<schema name=\"sales\">{}</schema>",
        table("orders", "", "")
    );
    let v2 = format!(
        "<schema name=\"sales\"><table name=\"orders\"><columns>{ID}{columns}</columns>{index}\
         </table><view name=\"notes\">select note from sales_orders</view></schema>"
    );

    database
        .apply(&install_sql(
            &v1,
            GeneratorType::Sqlite,
            ForeignKeyMode::Relations,
        ))
        .await
        .expect("install");
    let migration = migration_sql(&v1, &v2, DatabaseType::Sqlite);
    database.apply(&migration).await.expect(&migration);

    database
        .apply("select note from sales_notes; drop index ix_orders1;")
        .await
        .expect(&migration);
}
