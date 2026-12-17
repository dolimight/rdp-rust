//! Where the connection bar sits in a full-screen session, and remembering it.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Top, "top"),
        (Self::Bottom, "bottom"),
        (Self::Left, "left"),
        (Self::Right, "right"),
    ];

    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    fn distance(self, (x, y): (i32, i32), (width, height): (i32, i32)) -> i32 {
        match self {
            Self::Top => y,
            Self::Bottom => height - 1 - y,
            Self::Left => x,
            Self::Right => width - 1 - x,
        }
    }

    /// Whether the pointer is pushed against this edge.
    pub fn touches(self, point: (i32, i32), area: (i32, i32)) -> bool {
        self.distance(point, area) <= 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub edge: Edge,
    /// From 0 at the top or left end of the edge to 1 at the other end.
    pub along: f32,
    /// A small button instead of the whole bar.
    pub small: bool,
    pub pinned: bool,
    pub network: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            edge: Edge::Top,
            along: 0.5,
            small: false,
            pinned: false,
            network: true,
        }
    }
}

impl Place {
    /// What was saved, or the defaults for everything that cannot be read.
    pub fn load(path: &Path, pinned: bool) -> Self {
        let mut place = Self {
            pinned,
            ..Self::default()
        };
        let text = std::fs::read_to_string(path).unwrap_or_default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match (key, value) {
                ("edge", name) => {
                    place.edge = Edge::ALL
                        .iter()
                        .find(|(_, known)| *known == name)
                        .map_or(place.edge, |(edge, _)| *edge);
                }
                ("along", value) => {
                    place.along = value
                        .parse()
                        .ok()
                        .filter(|along| (0.0..=1.0).contains(along))
                        .unwrap_or(place.along);
                }
                ("small", value) => place.small = value == "1",
                ("network", value) => place.network = value == "1",
                ("pinned", value) => place.pinned = value == "1",
                _ => {}
            }
        }
        place
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let (_, edge) = Edge::ALL
            .iter()
            .find(|(edge, _)| *edge == self.edge)
            .expect("every edge has a name");
        let (small, pinned) = (u8::from(self.small), u8::from(self.pinned));
        std::fs::write(
            path,
            format!(
                "edge={edge}\nalong={}\nsmall={small}\npinned={pinned}\nnetwork={}\n",
                self.along,
                u8::from(self.network)
            ),
        )
    }

    /// The top left corner of something of `size` at this place, `margin` away from the edges.
    pub fn position(&self, size: (i32, i32), area: (i32, i32), margin: i32) -> (i32, i32) {
        let slide = |length: i32, space: i32| {
            let room = (space - length - 2 * margin).max(0);
            margin + (room as f32 * self.along).round() as i32
        };
        match self.edge {
            Edge::Top => (slide(size.0, area.0), margin),
            Edge::Bottom => (slide(size.0, area.0), area.1 - size.1 - margin),
            Edge::Left => (margin, slide(size.1, area.1)),
            Edge::Right => (area.0 - size.0 - margin, slide(size.1, area.1)),
        }
    }

    /// Follows a drag to the edge next to the pointer.
    ///
    /// `size` gives the size at an edge. `grip` is how far from its start the thing is held.
    /// `snap` is the distance at which it jumps to the ends and the middle of the edge.
    pub fn drag(
        &mut self,
        pointer: (i32, i32),
        area: (i32, i32),
        size: impl Fn(Edge) -> (i32, i32),
        grip: i32,
        margin: i32,
        snap: i32,
    ) {
        // Without a lead for the current edge, the bar would flicker between two sides in a corner.
        let nearest = Edge::ALL
            .iter()
            .map(|(edge, _)| *edge)
            .min_by_key(|edge| edge.distance(pointer, area));
        let nearest = nearest.expect("there are four edges");
        if nearest.distance(pointer, area) + snap < self.edge.distance(pointer, area) {
            self.edge = nearest;
        }
        let size = size(self.edge);
        let (pointer, length, space) = match self.edge.is_vertical() {
            true => (pointer.1, size.1, area.1),
            false => (pointer.0, size.0, area.0),
        };
        let room = space - length - 2 * margin;
        if room <= 0 {
            return;
        }
        let start = (pointer - grip.min(length) - margin).clamp(0, room);
        self.along = match start {
            _ if start <= snap => 0.0,
            _ if room - start <= snap => 1.0,
            _ if (start - room / 2).abs() <= snap => 0.5,
            _ => start as f32 / room as f32,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (i32, i32) = (1920, 1080);

    fn bar(edge: Edge) -> (i32, i32) {
        if edge.is_vertical() {
            (40, 240)
        } else {
            (420, 40)
        }
    }

    fn dragged(from: Place, pointer: (i32, i32)) -> Place {
        let mut place = from;
        place.drag(pointer, AREA, bar, 20, 8, 16);
        place
    }

    #[test]
    fn goes_to_every_side() {
        for (pointer, edge) in [
            ((900, 5), Edge::Top),
            ((900, 1075), Edge::Bottom),
            ((5, 500), Edge::Left),
            ((1915, 500), Edge::Right),
        ] {
            let place = dragged(Place::default(), pointer);
            assert_eq!(place.edge, edge);
            let ((left, top), (width, height)) = (place.position(bar(edge), AREA, 8), bar(edge));
            assert!(
                left >= 8 && top >= 8 && left + width <= 1912 && top + height <= 1072,
                "{edge:?}"
            );
        }
    }

    #[test]
    fn follows_the_pointer_and_snaps() {
        let place = dragged(Place::default(), (600, 5));
        assert_eq!(place.position(bar(Edge::Top), AREA, 8), (580, 8));
        assert_eq!(dragged(place, (10, 5)).along, 0.0);
        assert_eq!(dragged(place, (1919, 5)).along, 1.0);
        assert_eq!(dragged(place, (775, 5)).along, 0.5);
    }

    #[test]
    fn keeps_its_side_in_a_corner() {
        let place = dragged(Place::default(), (3, 10));
        assert_eq!(place.edge, Edge::Top);
        assert_eq!(dragged(place, (3, 40)).edge, Edge::Left);
    }

    #[test]
    fn fits_a_screen_that_is_too_small() {
        let place = Place {
            along: 1.0,
            ..Place::default()
        };
        assert_eq!(place.position((420, 40), (300, 200), 8), (8, 8));
        let mut place = place;
        place.drag((100, 0), (300, 200), bar, 20, 8, 16);
        assert_eq!(place.along, 1.0);
    }

    #[test]
    fn is_remembered() {
        let path = std::env::temp_dir().join(format!("rdp-rust-place-{}", std::process::id()));
        let place = Place {
            edge: Edge::Right,
            along: 0.25,
            small: true,
            pinned: true,
            network: false,
        };
        place.save(&path).unwrap();
        assert_eq!(Place::load(&path, false), place);
        std::fs::write(&path, "edge=middle\nalong=7\nnonsense\n").unwrap();
        assert_eq!(
            Place::load(&path, true),
            Place {
                pinned: true,
                ..Place::default()
            }
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(Place::load(&path, false), Place::default());
    }
}
