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
    let (old, new) = (model(old), model(new));
    let change_set = SchemaDiffEngine::diff(old.find_schema(None), new.find_schema(None));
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
