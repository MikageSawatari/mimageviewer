//! Bounded streaming traversal of the ONNX fields capable of carrying tensors or graphs.
use super::Cancellation;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

#[derive(Clone, Copy)]
enum Message {
    Model,
    Graph,
    Node,
    Attribute,
    Tensor,
    Sparse,
    Function,
    Opset,
}

struct Scanner<'a, R> {
    reader: R,
    position: u64,
    fields: u64,
    cancel: &'a Cancellation,
    graph: bool,
}

fn invalid() -> String {
    "このモデルは読めません (ONNX の形式が正しくありません)".into()
}

pub(super) fn scan(path: &Path, cancel: &Cancellation) -> Result<(), String> {
    let reader = File::open(path).map_err(|e| e.to_string())?;
    let size = reader.metadata().map_err(|e| e.to_string())?.len();
    let mut scanner = Scanner {
        reader: BufReader::new(reader),
        position: 0,
        fields: 0,
        cancel,
        graph: false,
    };
    scanner.message(Message::Model, size, 0)?;
    if !scanner.graph {
        return Err(invalid());
    }
    Ok(())
}

impl<R: Read + Seek> Scanner<'_, R> {
    fn varint(&mut self, end: u64) -> Result<u64, String> {
        let mut value = 0;
        for index in 0..10 {
            if self.position >= end {
                return Err(invalid());
            }
            let mut byte = [0];
            self.reader.read_exact(&mut byte).map_err(|_| invalid())?;
            self.position = self.position.checked_add(1).ok_or_else(invalid)?;
            if index == 9 && byte[0] > 1 {
                return Err(invalid());
            }
            value |= u64::from(byte[0] & 0x7f) << (index * 7);
            if byte[0] & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(invalid())
    }

    fn skip(&mut self, count: u64, end: u64) -> Result<(), String> {
        let position = self
            .position
            .checked_add(count)
            .filter(|p| *p <= end)
            .ok_or_else(invalid)?;
        self.reader
            .seek_relative(i64::try_from(count).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        self.position = position;
        Ok(())
    }

    fn string(&mut self, end: u64) -> Result<String, String> {
        let size = end
            .checked_sub(self.position)
            .filter(|n| *n <= 256)
            .ok_or_else(invalid)?;
        let mut bytes = vec![0; size as usize];
        self.reader.read_exact(&mut bytes).map_err(|_| invalid())?;
        self.position = end;
        String::from_utf8(bytes).map_err(|_| invalid())
    }

    fn message(&mut self, message: Message, end: u64, depth: u32) -> Result<(), String> {
        if depth > 64 {
            return Err(invalid());
        }
        while self.position < end {
            self.cancel.check()?;
            self.fields = self
                .fields
                .checked_add(1)
                .filter(|n| *n <= 10_000_000)
                .ok_or_else(invalid)?;
            let key = self.varint(end)?;
            let field = u32::try_from(key >> 3)
                .ok()
                .filter(|n| *n > 0 && *n <= 0x1fff_ffff)
                .ok_or_else(invalid)?;
            let wire = (key & 7) as u8;
            if let Some(expected) = expected_wire(message, field) {
                // ONNX numeric repeated fields may legally be packed or unpacked.
                if wire != expected
                    && !(expected == 6 && (wire == 0 || wire == 2))
                    && !(expected == 7 && (wire == 5 || wire == 2))
                    && !(expected == 8 && (wire == 1 || wire == 2))
                {
                    return Err(invalid());
                }
            }
            let field_end = match wire {
                0 => {
                    let value = self.varint(end)?;
                    if matches!(message, Message::Tensor) && field == 14 && value != 0 {
                        return Err("このモデルは読めません (外部データを使っています)".into());
                    }
                    continue;
                }
                1 => {
                    self.skip(8, end)?;
                    continue;
                }
                5 => {
                    self.skip(4, end)?;
                    continue;
                }
                2 => {
                    let size = self.varint(end)?;
                    self.position
                        .checked_add(size)
                        .filter(|p| *p <= end)
                        .ok_or_else(invalid)?
                }
                _ => return Err(invalid()),
            };
            if matches!(message, Message::Tensor) && field == 13 {
                return Err("このモデルは読めません (外部データを使っています)".into());
            }
            if matches!(message, Message::Model) && field == 20 {
                return Err("このモデルは読めません (学習用の情報があります)".into());
            }
            let child = match (message, field) {
                (Message::Model, 7) => {
                    self.graph = true;
                    Some(Message::Graph)
                }
                (Message::Model, 25) => Some(Message::Function),
                (Message::Model, 8) | (Message::Function, 9) => Some(Message::Opset),
                (Message::Graph, 1) | (Message::Function, 7) => Some(Message::Node),
                (Message::Graph, 5) | (Message::Attribute, 5 | 10) | (Message::Sparse, 1 | 2) => {
                    Some(Message::Tensor)
                }
                (Message::Graph, 15) | (Message::Attribute, 22 | 23) => Some(Message::Sparse),
                (Message::Node, 5) | (Message::Function, 11) => Some(Message::Attribute),
                (Message::Attribute, 6 | 11) => Some(Message::Graph),
                _ => None,
            };
            if let Some(child) = child {
                self.message(child, field_end, depth + 1)?;
            } else if matches!(
                (message, field),
                (Message::Node, 7) | (Message::Function, 10) | (Message::Opset, 1)
            ) {
                if !matches!(self.string(field_end)?.as_str(), "" | "ai.onnx") {
                    return Err("このモデルは読めません (対応しない演算子です)".into());
                }
            } else if matches!(
                (message, field),
                (Message::Node, 4) | (Message::Attribute, 1) | (Message::Function, 1)
            ) {
                self.string(field_end)?;
            } else {
                self.skip(field_end - self.position, field_end)?;
            }
        }
        if self.position != end {
            return Err(invalid());
        }
        Ok(())
    }
}

/// 6/7/8 mean packed-or-unpacked varint/fixed32/fixed64 respectively.
fn expected_wire(message: Message, field: u32) -> Option<u8> {
    use Message::*;
    match (message, field) {
        (Model, 1 | 5) | (Opset, 2) | (Tensor, 2 | 14) | (Attribute, 3 | 20) => Some(0),
        (Tensor, 1 | 5 | 7 | 11) | (Sparse, 3) | (Attribute, 8) => Some(6),
        (Tensor, 4) | (Attribute, 7) => Some(7),
        (Tensor, 10) => Some(8),
        (Attribute, 2) => Some(5),
        (Model, 2 | 3 | 4 | 6 | 7 | 8 | 14 | 20 | 25)
        | (Graph, 1 | 2 | 5 | 10 | 11 | 12 | 13 | 14 | 15 | 16)
        | (Node, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9)
        | (Attribute, 1 | 4 | 5 | 6 | 9 | 10 | 11 | 13 | 14 | 15 | 21 | 22 | 23)
        | (Tensor, 3 | 6 | 8 | 9 | 12 | 13 | 16)
        | (Sparse, 1 | 2)
        | (Function, 1 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14)
        | (Opset, 1) => Some(2),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn scan_bytes(bytes: &[u8]) -> Result<(), String> {
    let cancel = Cancellation::default();
    let mut scanner = Scanner {
        reader: std::io::Cursor::new(bytes),
        position: 0,
        fields: 0,
        cancel: &cancel,
        graph: false,
    };
    scanner.message(Message::Model, bytes.len() as u64, 0)?;
    if scanner.graph {
        Ok(())
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod limits_tests {
    use super::*;

    #[test]
    fn total_field_budget_is_enforced_before_reading_another_field() {
        let cancel = Cancellation::default();
        let mut scanner = Scanner {
            reader: std::io::Cursor::new([0x3a, 0]),
            position: 0,
            fields: 10_000_000,
            cancel: &cancel,
            graph: false,
        };
        assert!(scanner.message(Message::Model, 2, 0).is_err());
        assert_eq!(scanner.position, 0);
    }
}
