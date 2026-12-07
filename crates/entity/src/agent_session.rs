use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "agent_sessions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub machine_id: i64,
    pub agent: String,
    pub external_id: String,
    pub cwd: Option<String>,
    pub git_repo: Option<String>,
    pub git_branch: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub summary_at: Option<TimeDateTimeWithTimeZone>,
    pub last_prompt: Option<String>,
    pub activity: Option<String>,
    pub state: String,
    pub resume_cmd: Option<String>,
    pub started_at: TimeDateTimeWithTimeZone,
    pub last_activity_at: TimeDateTimeWithTimeZone,
    pub recap: Option<String>,
    pub recap_at: Option<TimeDateTimeWithTimeZone>,
    pub last_message: Option<String>,
    pub last_message_at: Option<TimeDateTimeWithTimeZone>,
    pub seen_at: Option<TimeDateTimeWithTimeZone>,
    pub version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::machine::Entity",
        from = "Column::MachineId",
        to = "super::machine::Column::Id",
        on_delete = "Cascade"
    )]
    Machine,
}

impl Related<super::machine::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Machine.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
