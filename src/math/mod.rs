pub mod aabb;
pub(crate) mod bvh;
pub mod color;
pub mod frustum;
pub mod transform;

use glam::Vec4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl RectI {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn min_x(self) -> i32 {
        self.x
    }

    pub const fn min_y(self) -> i32 {
        self.y
    }

    pub const fn max_x(self) -> i32 {
        self.x + self.width
    }

    pub const fn max_y(self) -> i32 {
        self.y + self.height
    }

    pub const fn width(self) -> i32 {
        self.width
    }

    pub const fn height(self) -> i32 {
        self.height
    }

    pub fn union(self, other: Self) -> Self {
        let min_x = self.min_x().min(other.min_x());
        let min_y = self.min_y().min(other.min_y());
        let max_x = self.max_x().max(other.max_x());
        let max_y = self.max_y().max(other.max_y());
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    pub fn to_vec4(self) -> Vec4 {
        Vec4::new(
            self.min_x() as f32,
            self.min_y() as f32,
            self.max_x() as f32,
            self.max_y() as f32,
        )
    }
}
