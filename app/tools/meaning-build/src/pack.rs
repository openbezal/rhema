//! Turns the published LEAF model (`model_fp16.onnx`, its `_data` and `tokenizer.json`)
//! into the one small file Rhema reads.

use std::collections::HashMap;
use std::path::Path;

use rhema_meaning::model::{write_front, write_table};

/// Takes one table of numbers out of the model, checking its size.
type Take<'a> = dyn FnMut(&str, usize) -> Result<Vec<f32>, Fail> + 'a;

type Fail = Box<dyn std::error::Error>;

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of one protobuf message: the little of it that ONNX files use.
fn fields(mut b: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    fn number(b: &mut &[u8]) -> Option<u64> {
        let mut out = 0;
        for shift in (0..64).step_by(7) {
            let (c, rest) = b.split_first()?;
            *b = rest;
            out |= u64::from(c & 127) << shift;
            if *c < 128 {
                return Some(out);
            }
        }
        None
    }
    let mut out = Vec::new();
    while !b.is_empty() {
        let key = number(&mut b)?;
        let size = match key & 7 {
            0 => {
                out.push((key >> 3, Field::Number(number(&mut b)?)));
                continue;
            }
            1 => 8,
            2 => usize::try_from(number(&mut b)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (value, rest) = b.split_at_checked(size)?;
        b = rest;
        out.push((key >> 3, Field::Bytes(value)));
    }
    Some(out)
}

fn half(b: [u8; 2]) -> f32 {
    let n = u16::from_le_bytes(b);
    let (power, part) = (i32::from(n >> 10 & 31), f32::from(n & 1023));
    let size = if power == 0 { part * 2f32.powi(-24) } else { (1024.0 + part) * 2f32.powi(power - 25) };
    if n >> 15 == 1 { -size } else { size }
}

/// Every weight by name, all of them half precision.
fn weights(model: &[u8], data: &[u8]) -> Option<HashMap<String, Vec<f32>>> {
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok();
    let mut out = HashMap::new();
    for (_, graph) in fields(model)?.into_iter().filter(|(n, _)| *n == 7) {
        let Field::Bytes(graph) = graph else { return None };
        for (n, tensor) in fields(graph)? {
            let (5, Field::Bytes(tensor)) = (n, tensor) else { continue };
            let (mut name, mut kind, mut raw, mut from, mut size) = (String::new(), 0, None, 0, None);
            for f in fields(tensor)? {
                match f {
                    (2, Field::Number(k)) => kind = k,
                    (8, Field::Bytes(b)) => name = text(b)?,
                    (9, Field::Bytes(b)) => raw = Some(b),
                    (13, Field::Bytes(b)) => {
                        let mut pair = fields(b)?.into_iter().filter_map(|(_, f)| match f {
                            Field::Bytes(b) => text(b),
                            Field::Number(_) => None,
                        });
                        match (pair.next()?.as_str(), pair.next()?) {
                            ("offset", v) => from = v.parse().ok()?,
                            ("length", v) => size = Some(v.parse::<usize>().ok()?),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            if kind == 10 {
                let raw = match size {
                    Some(size) => data.get(from..)?.get(..size)?,
                    None => raw?,
                };
                out.insert(name, raw.as_chunks::<2>().0.iter().map(|b| half(*b)).collect());
            }
        }
    }
    Some(out)
}

pub fn pack(folder: &Path) -> Result<Vec<u8>, Fail> {
    let read = |name: &str| std::fs::read(folder.join(name)).map_err(|e| format!("{name}: {e}"));
    let mut w = weights(&read("model_fp16.onnx")?, &read("model_fp16.onnx_data")?).ok_or("the model file is damaged")?;
    let mut take = |name: &str, size: usize| -> Result<Vec<f32>, Fail> {
        let v = w.remove(name).ok_or_else(|| format!("the model has no {name}"))?;
        if v.len() == size { Ok(v) } else { Err(format!("{name} has {} numbers, not {size}", v.len()).into()) }
    };
    let tokenizer: serde_json::Value = serde_json::from_slice(&read("tokenizer.json")?)?;
    let vocabulary = tokenizer["model"]["vocab"].as_object().ok_or("tokenizer.json has no vocabulary")?;
    let mut vocabulary: Vec<_> = vocabulary.iter().map(|(word, id)| (id.as_u64(), word.as_str())).collect();
    vocabulary.sort_unstable();
    if !vocabulary.iter().zip(0..).all(|((id, _), n)| *id == Some(n)) {
        return Err("the vocabulary has gaps".into());
    }
    let vocabulary = vocabulary.into_iter().map(|(_, word)| word).collect::<Vec<_>>().join("\n");
    let list = |out: &mut Vec<u8>, v: &[f32]| out.extend(v.iter().flat_map(|x| x.to_le_bytes()));

    let mut out = write_front(&vocabulary);
    write_table(&mut out, &take(".model.embeddings.word_embeddings.weight", vocabulary.lines().count() * 384)?, 384);
    let kind = take(".model.embeddings.token_type_embeddings.weight", 2 * 384)?;
    let mut places = take(".model.embeddings.position_embeddings.weight", 512 * 384)?;
    for row in places.chunks_mut(384) {
        row.iter_mut().zip(&kind).for_each(|(x, k)| *x += k);
    }
    write_table(&mut out, &places, 384);
    let norm = |out: &mut Vec<u8>, take: &mut Take, name: String| {
        for part in ["weight", "bias"] {
            list(out, &take(&format!("{name}_layernorm.{part}"), 384)?);
        }
        Ok::<_, Fail>(())
    };
    norm(&mut out, &mut take, "model.layers.-1.embeddings_norm".into())?;
    for n in 0..6 {
        let layer = format!("model.layers.{n}.");
        for (name, from, to) in [
            ("attn.q_proj", 384, 384),
            ("attn.k_proj", 384, 384),
            ("attn.v_proj", 384, 384),
            ("attn.o_proj", 384, 384),
            ("", 0, 0),
            ("mlp.fc1", 384, 1536),
            ("mlp.fc2", 1536, 384),
        ] {
            if name.is_empty() {
                norm(&mut out, &mut take, format!("{layer}attention_output_norm"))?;
                continue;
            }
            write_table(&mut out, &take(&format!("{layer}{name}.MatMul.weight"), from * to)?, to);
            list(&mut out, &take(&format!("{layer}{name}.Add.bias"), to)?);
        }
        norm(&mut out, &mut take, format!("{layer}mlp_output_norm"))?;
    }
    write_table(&mut out, &take("/model/st/dense_1.weight", 384 * 768)?, 768);
    list(&mut out, &take("/model/st/dense_1.bias", 768)?);
    Ok(out)
}
