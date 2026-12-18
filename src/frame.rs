//! One output rectangle in the sprite's rig canvas coordinates.
use crate::{Result, args::Parsed, output::usage};
use serde_json::{Value, json};

const MAX_EDGE_COORDINATE: f64 = 8192.0;
const WHOLE_PIXEL_TOLERANCE: f64 = 1e-7;

pub struct Edit {
    width: Option<u16>,
    height: Option<u16>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
    reset: bool,
}

impl Edit {
    pub fn parse(flags: &Parsed) -> Result<Self> {
        let edit = Self {
            width: size_flag(flags, "width")?,
            height: size_flag(flags, "height")?,
            anchor_x: anchor_flag(flags, "anchor-x")?,
            anchor_y: anchor_flag(flags, "anchor-y")?,
            reset: flags.has("reset"),
        };
        if edit.reset && edit.has_values() {
            return usage("--reset cannot be combined with frame dimensions or anchor coordinates");
        }
        Ok(edit)
    }

    fn has_values(&self) -> bool {
        self.width.is_some()
            || self.height.is_some()
            || self.anchor_x.is_some()
            || self.anchor_y.is_some()
    }

    pub fn changes_frame(&self) -> bool {
        self.reset || self.has_values()
    }
}

fn size_flag(flags: &Parsed, name: &str) -> Result<Option<u16>> {
    flags
        .value(name)
        .map(|text| {
            text.parse::<u16>()
                .ok()
                .filter(|size| (8..=2048).contains(size))
                .ok_or_else(|| {
                    crate::output::Usage(format!("--{name} must be a whole number from 8 to 2048"))
                })
                .map_err(Into::into)
        })
        .transpose()
}

fn anchor_flag(flags: &Parsed, name: &str) -> Result<Option<f64>> {
    flags
        .value(name)
        .map(|text| {
            text.parse::<f64>()
                .ok()
                .filter(|coordinate| coordinate.is_finite())
                .ok_or_else(|| crate::output::Usage(format!("--{name} must be a finite number")))
                .map_err(Into::into)
        })
        .transpose()
}

#[derive(Clone, Copy)]
struct Edge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Edge {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            x0: value["x0"].as_f64()?,
            y0: value["y0"].as_f64()?,
            x1: value["x1"].as_f64()?,
            y1: value["y1"].as_f64()?,
        })
    }

    fn size(self) -> [f64; 2] {
        [self.x1 - self.x0, self.y1 - self.y0]
    }

    fn json(self) -> Value {
        json!({"x0": self.x0, "y0": self.y0, "x1": self.x1, "y1": self.y1})
    }

    fn valid(self) -> bool {
        [self.x0, self.y0, self.x1, self.y1]
            .into_iter()
            .all(|p| p.abs() <= MAX_EDGE_COORDINATE)
            && self.size().into_iter().all(|span| {
                (8.0..=2048.0).contains(&span.round())
                    && (span - span.round()).abs() <= WHOLE_PIXEL_TOLERANCE
            })
    }
}

pub fn valid_edge(value: &Value) -> bool {
    value.is_null() || Edge::read(value).is_some_and(Edge::valid)
}

pub const EDGE_REQUIREMENTS: &str = "sprite.edge must be null or four coordinates within ±8192 with whole-pixel dimensions from 8 to 2048";

pub struct Frame {
    canvas: [f64; 2],
    rig_anchor: [f64; 2],
    edge: Option<Edge>,
}

impl Frame {
    pub fn read(sprite: &Value) -> Result<Self> {
        let [width, height] =
            pair(&sprite["canvas"]).ok_or("the sprite has no valid rig canvas")?;
        let rig_anchor = pair(&sprite["anchor"]).ok_or("the sprite has no valid rig anchor")?;
        let edge = if sprite["edge"].is_null() {
            None
        } else {
            Some(Edge::read(&sprite["edge"]).ok_or("the sprite has no valid frame coordinates")?)
        };
        Ok(Self {
            canvas: [width, height],
            rig_anchor,
            edge,
        })
    }

    fn bounds(&self) -> Edge {
        self.edge.unwrap_or(Edge {
            x0: 0.0,
            y0: 0.0,
            x1: self.canvas[0],
            y1: self.canvas[1],
        })
    }

    pub fn apply(&mut self, edit: Edit) -> Result<()> {
        if edit.reset {
            self.edge = None;
            return Ok(());
        }
        let bounds = self.bounds();
        let [current_width, current_height] = bounds.size();
        let x0 = edit.anchor_x.map_or(bounds.x0, |x| self.rig_anchor[0] - x);
        let y0 = edit.anchor_y.map_or(bounds.y0, |y| self.rig_anchor[1] - y);
        let width = edit.width.map_or(current_width.round(), f64::from);
        let height = edit.height.map_or(current_height.round(), f64::from);
        let edge = Edge {
            x0,
            y0,
            x1: x0 + width,
            y1: y0 + height,
        };
        if !edge.valid() {
            return usage(
                "the frame would exceed the sprite edge limits. Use coordinates within ±8192 and dimensions from 8 to 2048",
            );
        }
        self.edge = Some(edge);
        Ok(())
    }

    pub fn edge_json(&self) -> Value {
        self.edge.map_or(Value::Null, Edge::json)
    }

    pub fn result(&self, id: &str, revision: i64) -> Value {
        let bounds = self.bounds();
        let [width, height] = bounds.size();
        let anchor = [
            self.rig_anchor[0] - bounds.x0,
            self.rig_anchor[1] - bounds.y0,
        ];
        json!({
            "sprite": id,
            "revision": revision,
            "width": width.round() as i64,
            "height": height.round() as i64,
            "anchor": anchor,
            "edge": self.edge_json(),
            "canvas": self.canvas,
            "rig_anchor": self.rig_anchor,
        })
    }
}

fn pair(value: &Value) -> Option<[f64; 2]> {
    let [x, y] = value.as_array()?.as_slice() else {
        return None;
    };
    Some([x.as_f64()?, y.as_f64()?])
}
