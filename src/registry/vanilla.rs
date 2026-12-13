use super::*;
use rustytunnel::protocol::{VoxelCells, VoxelShape, VoxelShapeNameEntry};

fn compound(value: Value) -> Result<Compound> {
    match value {
        Value::Compound(map) => Ok(map),
        _ => bail!("expected NBT compound"),
    }
}
fn root(mut bytes: &[u8], encoding: Encoding) -> Result<Compound> {
    let data = compound(Tag::read(&mut bytes, encoding)?.value)?;
    ensure!(bytes.is_empty(), "trailing registry bytes");
    Ok(data)
}
fn number(tag: &Compound, key: &str) -> Result<i32> {
    match tag.get(key) {
        Some(Value::Byte(n)) => Ok((*n).into()),
        Some(Value::Short(n)) => Ok((*n).into()),
        Some(Value::Int(n)) => Ok(*n),
        _ => bail!("missing integer {key}"),
    }
}
fn name(tag: &mut Compound) -> Result<String> {
    match tag.remove("name") {
        Some(Value::String(s)) => Ok(s),
        _ => bail!("missing name"),
    }
}
fn list(tag: &mut Compound, key: &str) -> Result<Vec<Value>> {
    match tag.remove(key) {
        Some(Value::List(l)) => Ok(l),
        _ => bail!("missing list {key}"),
    }
}
fn coords(tag: &mut Compound, key: &str) -> Result<Vec<f32>> {
    list(tag, key)?
        .into_iter()
        .map(|v| match v {
            Value::Float(n) => Ok(n),
            _ => bail!("invalid coordinate"),
        })
        .collect()
}
fn shapes() -> Result<VoxelShapes> {
    let mut data = root(
        include_bytes!("../../data/voxel_shapes.nbt"),
        Encoding::NetworkLittleEndian,
    )?;
    let mut result = VoxelShapes {
        custom_shape_count: number(&data, "custom_shape_count")?.try_into()?,
        ..Default::default()
    };
    for entry in list(&mut data, "name_map")? {
        let mut item = compound(entry)?;
        result.name_map.push(VoxelShapeNameEntry {
            name: name(&mut item)?,
            id: number(&item, "id")?.try_into()?,
        });
    }
    for shape in list(&mut data, "shapes")? {
        let mut shape = compound(shape)?;
        let mut cells = compound(shape.remove("cells").context("missing cells")?)?;
        let storage = match cells.remove("storage") {
            Some(Value::ByteArray(buf)) => buf,
            Some(Value::List(values)) => values
                .into_iter()
                .map(|v| match v {
                    Value::Byte(n) => Ok(n),
                    _ => bail!("invalid voxel"),
                })
                .collect::<Result<_>>()?,
            _ => bail!("missing voxel storage"),
        };
        result.shapes.push(VoxelShape {
            cells: VoxelCells {
                x_size: number(&cells, "x_size")?.try_into()?,
                y_size: number(&cells, "y_size")?.try_into()?,
                z_size: number(&cells, "z_size")?.try_into()?,
                storage,
            },
            x_coordinates: coords(&mut shape, "x_coordinates")?,
            y_coordinates: coords(&mut shape, "y_coordinates")?,
            z_coordinates: coords(&mut shape, "z_coordinates")?,
        });
    }
    Ok(result)
}
impl RegistryBuilder {
    pub fn vanilla() -> Result<Self> {
        let mut builder = Self::default();
        let mut bytes = &include_bytes!("../../data/block_states.nbt")[..];
        while !bytes.is_empty() {
            let tag = Tag::read(&mut bytes, Encoding::NetworkLittleEndian)?;
            builder
                .states
                .push(BlockState::from_nbt(compound(tag.value)?)?);
        }
        let mut driven = root(
            include_bytes!("../../data/data_driven_blocks.nbt"),
            Encoding::LittleEndian,
        )?;
        for value in list(&mut driven, "blocks")? {
            let mut entry = compound(value)?;
            builder.blocks.push(BlockEntry {
                name: name(&mut entry)?,
                properties: compound(entry.remove("components").context("missing components")?)?,
            });
        }
        for (name, value) in root(
            include_bytes!("../../data/vanilla_items.nbt"),
            Encoding::NetworkLittleEndian,
        )? {
            let mut entry = compound(value)?;
            builder.items.push(ItemEntry {
                runtime_id: number(&entry, "runtime_id")?.try_into()?,
                component_based: number(&entry, "component_based").unwrap_or(0) != 0,
                version: number(&entry, "version").unwrap_or(0),
                data: entry
                    .remove("data")
                    .map(compound)
                    .transpose()?
                    .unwrap_or_default(),
                name,
            });
        }
        builder.shapes = shapes()?;
        Ok(builder)
    }
}
