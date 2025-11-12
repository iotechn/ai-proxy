use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq)]
#[sea_orm(table_name = "api_keys")]
pub struct Model {
	#[sea_orm(primary_key)]
	pub id: u64,
	pub api_key: String,
	pub balance_microcents: i64,
	pub disabled: bool,
	pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

pub mod recharge {
	use sea_orm::entity::prelude::*;

	#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq)]
	#[sea_orm(table_name = "recharges")]
	pub struct Model {
		#[sea_orm(primary_key)]
		pub id: u64,
		pub api_key_id: u64,
		pub amount_microcents: i64,
		pub note: Option<String>,
		pub created_at: DateTimeWithTimeZone,
	}

	#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
	pub enum Relation {}

	impl ActiveModelBehavior for ActiveModel {}
}

pub mod model_price {
	use sea_orm::entity::prelude::*;

	#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq)]
	#[sea_orm(table_name = "model_prices")]
	pub struct Model {
		#[sea_orm(primary_key)]
		pub id: u64,
		pub model_name: String,
		// Price per 1M tokens in USD (e.g., 1.250 for $1.250 / 1M tokens)
		pub input_price_per_1m: rust_decimal::Decimal,
		pub output_price_per_1m: rust_decimal::Decimal,
		pub created_at: DateTimeWithTimeZone,
		pub updated_at: DateTimeWithTimeZone,
	}

	#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
	pub enum Relation {}

	impl ActiveModelBehavior for ActiveModel {}
}


