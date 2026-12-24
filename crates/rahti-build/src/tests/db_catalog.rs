use super::*;
use crate::tree::Tree;

#[test]
fn table_evidence_keeps_only_declarations_and_direct_call_sites() {
    let tree = Tree::new("catalog");
    tree.file("item.rs",r#"
        #[sea_orm(table_name="order_item",schema_name="store")]
        struct Model {
            #[sea_orm(primary_key,auto_increment=false)] id:i64,
            #[sea_orm(column_name="external_ref", unique)] reference:Option<String>,
            #[sea_orm(ignore)] transient: String,
        }
        enum Relation {
            #[sea_orm(belongs_to="super::order::Entity",from="Column::Parent",to="super::order::Column::Id")]
            Order,
        }
    "#);
    tree.file("migration.rs",r#"
        impl MigrationTrait for Migration {
            async fn up(&self,m:&Manager){
                m.create_table(Table::create().table(OrderItem::Table)
                    .col(pk_auto(OrderItem::Id)).col(string_null(OrderItem::ExternalRef).unique_key()).to_owned()).await;
                m.create_index(Index::create().name("idx_order").table(OrderItem::Table)
                    .col(OrderItem::ExternalRef).col(OrderItem::Id).unique().to_owned()).await;
                m.execute_unprepared("secret raw SQL").await;
            }
            async fn down(&self,m:&Manager){m.drop_table(Table::drop().table(OrderItem::Table)).await;}
        }
    "#);
    tree.file(
        "page.rs",
        r#"
        use crate::models::item::{self,Entity as Items};
        async fn page(){
            let query=Items::find_by_id("sensitive input");
            query.one(db()).await;
            let mut active:item::ActiveModel=row.into();
            active.update(db()).await;
            let active=other();
            active.update(db()).await;
            network.all(db()).await;
            item::Entity::find();
        }
        impl Store {
            async fn insert(&self){
                use crate::models::item as local;
                let value=local::ActiveModel { ..Default::default() };
                value.insert(db()).await;
            }
        }
    "#,
    );
    let path = |s: &str| tree.path().join(s).to_string_lossy().to_string();
    let scan = Scan {
        models: vec![path("item.rs")],
        migrations: vec![path("migration.rs")],
        watched: vec![],
        modules: vec![],
        catalog: Value::Null,
    };
    let page = path("page.rs");
    let catalog = build(&scan, &[], BTreeSet::from([page.as_str()]));
    let t = &catalog["tables"][0];
    assert_eq!(t["name"], "order_item");
    assert_eq!(t["schema"], "store");
    assert_eq!(t["columns"].as_array().unwrap().len(), 2);
    assert_eq!(t["columns"][0]["primaryKey"], true);
    assert_eq!(t["columns"][1]["optional"], true);
    assert_eq!(t["columns"][1]["name"], "external_ref");
    assert_eq!(t["relations"][0]["kind"], "belongs_to");
    assert_eq!(t["migrations"].as_array().unwrap().len(), 2);
    assert_eq!(t["migrations"][0]["columns"][1]["unique"], true);
    assert_eq!(t["migrations"][1]["index"], "idx_order");
    assert_eq!(t["migrations"][1]["columns"][0]["name"], "external_ref");
    assert_eq!(t["migrations"][1]["columns"][1]["name"], "id");
    assert_eq!(t["readers"].as_array().unwrap().len(), 1);
    assert_eq!(t["writers"].as_array().unwrap().len(), 2);
    assert_eq!(t["writers"][1]["function"], "insert");
    assert_eq!(catalog["gaps"].as_array().unwrap().len(), 1);
    assert!(!catalog.to_string().contains("secret raw SQL"));
    assert!(!catalog.to_string().contains("sensitive input"));
}

#[test]
fn columns_have_the_names_seaorm_gives_them_and_relation_fields_are_none() {
    let tree = Tree::new("catalog-names");
    tree.file(
        "item.rs",
        r#"
        #[sea_orm(table_name = "item", rename_all = "camelCase")]
        struct Model {
            #[sea_orm(primary_key)] id: i32,
            long_name: String,
            #[sea_orm(column_name = "kept_name")] other_name: String,
            #[sea_orm(belongs_to, from = "group_ref", to = "id")]
            group: HasOne<super::group::Entity>,
            #[sea_orm(has_many)] parts: HasMany<super::part::Entity>,
        }
    "#,
    );
    tree.file(
        "plain.rs",
        r#"
        #[sea_orm(table_name = "plain")]
        struct Model { #[sea_orm(primary_key)] id: i32, type_: String, r#move: String }
    "#,
    );
    let entities = entities(tree.path()).unwrap();
    let names = |table: &str| -> Vec<String> {
        let entity = entities.iter().find(|e| e["name"] == table).unwrap();
        let columns = entity["columns"].as_array().unwrap();
        columns
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names("item"), ["id", "longName", "kept_name"]);
    assert_eq!(names("plain"), ["id", "type", "move"]);
    let item = entities.iter().find(|e| e["name"] == "item").unwrap();
    assert_eq!(item["relations"][0]["kind"], "belongs_to");
    assert_eq!(item["relations"][0]["from"], "group_ref");
    assert_eq!(item["relations"][1]["kind"], "has_many");
}

/// The names a run of SeaORM gives these fields.
#[test]
fn every_case_style_names_a_column_as_seaorm_does() {
    for (style, field, column) in [
        (Some("UPPERCASE"), "long_name", "LONGNAME"),
        (Some("SCREAMING_SNAKE_CASE"), "address_1", "ADDRESS1"),
        (Some("SCREAMING_SNAKE_CASE"), "long_name", "LONG_NAME"),
        (Some("snake_case"), "address_1", "address1"),
        (Some("kebab-case"), "address_1", "address1"),
        (Some("camelCase"), "long_name", "longName"),
        (None, "address_1", "address_1"),
        (None, "userId", "user_id"),
    ] {
        assert_eq!(column_of(field, style), column, "{style:?} {field}");
    }
}

#[test]
fn only_a_lone_number_is_left_for_the_database_to_count() {
    let numbered = |columns: &str| -> Vec<bool> {
        let tree = Tree::new("catalog-keys");
        tree.file(
            "item.rs",
            &format!("#[sea_orm(table_name = \"item\")] struct Model {{ {columns} }}"),
        );
        let item = entity(tree.path(), "item").unwrap();
        let columns = item["columns"].as_array().unwrap();
        columns.iter().map(|c| c["autoIncrement"] == true).collect()
    };
    let key = "#[sea_orm(primary_key)]";
    assert_eq!(numbered(&format!("{key} id: i32, n: i32")), [true, false]);
    assert_eq!(numbered(&format!("{key} id: String")), [false]);
    assert_eq!(numbered(&format!("{key} id: Uuid")), [false]);
    assert_eq!(numbered(&format!("{key} a: i32, {key} b: i32")), [false; 2]);
}

#[test]
fn a_join_reads_its_tables_and_an_unread_macro_is_a_gap() {
    let tree = Tree::new("catalog-join");
    tree.file(
        "item.rs",
        "#[sea_orm(table_name = \"item\")] struct Model { #[sea_orm(primary_key)] id: i32 }",
    );
    tree.file(
        "page.rs",
        "use crate::models::item;
        async fn page() {
            let kept = item::Entity::find().all(db());
            tokio::try_join!(
                item::Entity::find().count(db()),
                async { item::Entity::find().one(db()).await },
                kept,
            )?;
            tokio::select! { _ = item::Entity::find().one(db()) => {} };
        }",
    );
    let path = |s: &str| tree.path().join(s).to_string_lossy().to_string();
    let scan = Scan {
        models: vec![path("item.rs")],
        migrations: vec![],
        watched: vec![],
        modules: vec![],
        catalog: Value::Null,
    };
    let page = path("page.rs");
    let catalog = build(&scan, &[], BTreeSet::from([page.as_str()]));
    let readers = catalog["tables"][0]["readers"].as_array().unwrap();
    let lines: Vec<_> = readers
        .iter()
        .map(|r| r["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [5, 6, 3]);
    let gap = catalog["gaps"][0].as_str().unwrap();
    assert!(
        gap.ends_with("page.rs:9 select! was not inspected"),
        "{gap}"
    );
}
