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
