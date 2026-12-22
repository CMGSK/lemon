use pipewire::spa::utils::dict::DictRef;

pub enum Direction {
    Input,
    Output,
}

pub struct AudioNode<'a> {
    pub direction: Direction,
    pub name: &'a str,
    pub label: &'a str,
}

impl<'a> AudioNode<'a> {
    pub fn from_props(props: &'a DictRef) -> Option<Self> {
        let direction = match props.get("media.class")? {
            "Audio/Source" | "Audio/Source/Virtual" => Direction::Input,
            "Audio/Sink" | "Audio/Sink/Virtual" => Direction::Output,
            _ => return None,
        };
        let name = props.get("node.name")?;
        let label = props
            .get("node.description")
            .or_else(|| props.get("node.nick"))
            .unwrap_or(name);
        Some(Self {
            direction,
            name,
            label,
        })
    }
}
