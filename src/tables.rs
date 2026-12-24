//! What Bedrock calls Java's sounds, particles and entities, and some facts that Java's packets take for granted. Made by
//! `tools/make_data.py`, like the other files in `data/`.
use std::collections::HashMap;

const NAMES: &[u8] = include_bytes!("../data/names.bin");

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub name: String,
    pub volume: f32,
    pub pitch: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Particle {
    /// It has a name in Bedrock.
    Named(String),
    /// It's an event with this number.
    Event(i32),
}
/// A kind of entity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kind {
    /// Java's name for it.
    pub name: String,
    /// Bedrock's name for it. Empty if Bedrock has nothing like it.
    pub bedrock: String,
    pub width: f32,
    pub height: f32,
    /// How far above its feet Bedrock says that it is.
    pub offset: f32,
    /// What the entries of its data mean, by their number.
    pub data: Vec<String>,
}
impl Kind {
    pub fn is_boat(&self) -> bool {
        self.bedrock == "boat" || self.bedrock == "chest_boat"
    }
    pub fn is_living(&self) -> bool {
        self.data.iter().any(|d| d == "health")
    }
}
#[derive(Default)]
pub struct Tables {
    pub sounds: HashMap<String, Sound>,
    /// These four by Java's numbers.
    pub particles: Vec<Option<Particle>>,
    pub kinds: Vec<Kind>,
    stacks: Vec<i32>,
    /// How hard a block is, and if it needs the right tool.
    pub hardness: Vec<(f32, bool)>,
    /// Number of the icon, and the color, by Java's name.
    pub markers: HashMap<String, (u8, i32)>,
    /// Bedrock's tags for items by what is in them: the names in order, with spaces.
    pub tags: HashMap<String, String>,
}
/// Numbers of particles that are events in Bedrock.
fn event(name: &str) -> i32 {
    const PARTICLE: i32 = 0x4000;
    match name {
        "PARTICLE_SOUND_GUARDIAN_GHOST" => 2006,
        "SLIME" => PARTICLE | 38,
        "SNOWBALL_POOF" => PARTICLE | 15,
        "FALLING_BORDER_DUST" => PARTICLE | 67,
        "WITCH_SPELL" => PARTICLE | 45,
        "PARTICLE_CRIT" => 2012,
        _ => 0,
    }
}

impl Tables {
    pub fn new(items: &[String], blocks: &[String], particles: &[String], entities: &[String]) -> Self {
        let text = miniz_oxide::inflate::decompress_to_vec(NAMES).expect("the plugin's own data");
        let text = String::from_utf8(text).expect("the plugin's own data");
        let places = |l: &[String]| -> HashMap<String, usize> { l.iter().cloned().zip(0..).collect() };
        let (item, block, particle) = (places(items), places(blocks), places(particles));
        let mut t = Self {
            stacks: vec![64; items.len()],
            hardness: vec![(1.0, false); blocks.len()],
            particles: vec![None; particles.len()],
            ..Self::default()
        };
        let mut kinds = HashMap::new();
        for line in text.lines() {
            let mut w = line.split('\t');
            let mut next = || w.next().unwrap_or("");
            let (what, name) = (next(), next());
            match what {
                "sound" => {
                    let bedrock = next().to_owned();
                    let mut factor = || next().parse().unwrap_or(1.0);
                    t.sounds.insert(name.into(), Sound { name: bedrock, volume: factor(), pitch: factor() });
                }
                "particle" => {
                    if let Some(i) = particle.get(name) {
                        t.particles[*i] = match (next(), next()) {
                            ("bedrock_id", id) => Some(Particle::Named(id.into())),
                            (_, id) => Some(event(id)).filter(|e| *e != 0).map(Particle::Event),
                        };
                    }
                }
                "marker" => {
                    let icon = next().parse().unwrap_or(0);
                    t.markers.insert(name.into(), (icon, next().parse().unwrap_or(-1)));
                }
                "entity" => {
                    let bedrock = next().into();
                    let mut size = || next().parse().unwrap_or(0.0);
                    let (width, height, offset) = (size(), size(), size());
                    let data = next().split(' ').map(str::to_owned).collect();
                    kinds.insert(name.to_owned(), Kind { name: name.into(), bedrock, width, height, offset, data });
                }
                "stack" => {
                    if let Some(i) = item.get(name) {
                        t.stacks[*i] = next().parse().unwrap_or(64);
                    }
                }
                "tag" => _ = t.tags.insert(next().into(), format!("minecraft:{name}")),
                "block" => {
                    if let Some(i) = block.get(name) {
                        t.hardness[*i] = (next().parse().unwrap_or(1.0), next() == "1");
                    }
                }
                _ => {}
            }
        }
        let like = |name: &str, other: &str| Kind { name: name.into(), ..kinds.get(other).cloned().unwrap_or_default() };
        let kind = |name: &String| match name.as_str() {
            n if kinds.contains_key(n) => kinds[n].clone(),
            // newer than the tables
            "frostbite" => like(name, "stray"),
            "ice_ball" => like(name, "snowball"),
            n if n.ends_with("_boat") || n.ends_with("_raft") => {
                let bedrock = if n.contains("chest") { "chest_boat" } else { "boat" }.into();
                let base = kinds.get("minecart").map_or(vec![], |k| k.data[..8].to_vec());
                let own = ["data:structural_integrity", "data:hurt_direction", "data:hurt_ticks", "paddle_left", "paddle_right", "-"];
                let data = base.into_iter().chain(own.map(str::to_owned)).collect();
                Kind { name: name.clone(), bedrock, width: 1.6, height: 0.6, offset: 0.375, data }
            }
            _ => Kind { name: name.clone(), ..Kind::default() },
        };
        t.kinds = entities.iter().map(kind).collect();
        t
    }
    pub fn max_stack(&self, item: i32) -> i32 {
        self.stacks.get(item as usize).copied().unwrap_or(64)
    }
    /// What to play for a sound with a Java name (without `minecraft:`). Names that aren't Java's belong to resource packs.
    pub fn sound(&self, name: &str) -> Option<&Sound> {
        self.sounds.get(name).filter(|s| !s.name.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_things() {
        let l = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let t = Tables::new(&l("stone egg bow"), &l("air stone"), &l("flame item_slime"), &l("oak_boat zombie frostbite nonsense"));
        assert_eq!([0, 1, 2, 3].map(|i| t.max_stack(i)), [64, 16, 1, 64]);
        assert_eq!(t.hardness[1], (1.5, true));
        assert_eq!(t.particles[0], Some(Particle::Named("minecraft:basic_flame_particle".into())));
        assert_eq!(t.particles[1], Some(Particle::Event(0x4026)));
        assert_eq!(t.kinds.iter().map(|k| k.bedrock.as_str()).collect::<Vec<_>>(), ["boat", "zombie", "stray", ""]);
        assert!(t.kinds[0].is_boat() && t.kinds[1].is_living() && !t.kinds[0].is_living());
        assert_eq!(t.sound("entity.camel.saddle"), Some(&Sound { name: "mob.horse.leather".into(), volume: 0.5, pitch: 0.8 }));
    }
}
