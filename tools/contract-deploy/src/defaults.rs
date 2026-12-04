//! A default value for any type in the chain's own type registry: zeros, empty sequences, `None`, first variants.

use anyhow::{anyhow, Result};
use scale_info::{form::PortableForm, PortableRegistry, TypeDef, TypeDefPrimitive};
use subxt::dynamic::Value;

pub fn default_of(reg: &PortableRegistry, id: u32) -> Result<Value> {
	let ty = reg.resolve(id).ok_or_else(|| anyhow!("type {id} not in the registry"))?;
	Ok(match &ty.type_def {
		TypeDef::Composite(c) => fields(reg, &c.fields)?,
		TypeDef::Variant(v) => {
			let first = v.variants.first().ok_or_else(|| anyhow!("enum {id} without variants"))?;
			match fields(reg, &first.fields)? {
				Value { value: subxt::ext::scale_value::ValueDef::Composite(c), .. } => {
					Value::variant(first.name.clone(), c)
				},
				_ => unreachable!("fields() returns a composite"),
			}
		},
		TypeDef::Sequence(_) | TypeDef::BitSequence(_) => {
			Value::unnamed_composite(Vec::<Value>::new())
		},
		TypeDef::Array(a) => Value::unnamed_composite(
			(0..a.len)
				.map(|_| default_of(reg, a.type_param.id))
				.collect::<Result<Vec<_>>>()?,
		),
		TypeDef::Tuple(t) => Value::unnamed_composite(
			t.fields.iter().map(|f| default_of(reg, f.id)).collect::<Result<Vec<_>>>()?,
		),
		TypeDef::Compact(c) => default_of(reg, c.type_param.id)?,
		TypeDef::Primitive(p) => match p {
			TypeDefPrimitive::Bool => Value::bool(false),
			TypeDefPrimitive::Char => Value::char('\0'),
			TypeDefPrimitive::Str => Value::string(""),
			TypeDefPrimitive::I8
			| TypeDefPrimitive::I16
			| TypeDefPrimitive::I32
			| TypeDefPrimitive::I64
			| TypeDefPrimitive::I128
			| TypeDefPrimitive::I256 => Value::i128(0),
			_ => Value::u128(0),
		},
	})
}

fn fields(reg: &PortableRegistry, fs: &[scale_info::Field<PortableForm>]) -> Result<Value> {
	if fs.iter().all(|f| f.name.is_some()) && !fs.is_empty() {
		Ok(Value::named_composite(
			fs.iter()
				.map(|f| Ok((f.name.clone().expect("named"), default_of(reg, f.ty.id)?)))
				.collect::<Result<Vec<_>>>()?,
		))
	} else {
		Ok(Value::unnamed_composite(
			fs.iter().map(|f| default_of(reg, f.ty.id)).collect::<Result<Vec<_>>>()?,
		))
	}
}
