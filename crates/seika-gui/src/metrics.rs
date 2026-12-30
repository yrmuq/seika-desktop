use seika_core::config::AppConfig;
use std::{collections::BTreeMap, io, path::Path};

macro_rules! metrics {
    ($($name:ident => ($key:literal,$default:literal,$min:literal,$max:literal,$label:literal),)*) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Hash)]
        pub enum Metric {$($name,)*}
        impl Metric {
            pub const ALL:&[Self]=&[$(Self::$name,)*];
            pub fn spec(self)->(&'static str,u16,u16,u16,u32){
                match self {$(Self::$name=>($key,$default,$min,$max,$label),)*}
            }
        }
    }
}
metrics! {
SettingsWidth => ("settings_width",1060,540,1800,160),
SettingsHeight => ("settings_height",756,300,1400,161),
SelfAvatar => ("self_avatar",42,20,48,162),
TabsHeight => ("tabs_height",44,32,88,339),
ChatRowHeight => ("chat_row_height",67,46,180,329),
ChatAvatar => ("chat_avatar",46,20,64,163),
HeaderAvatar => ("header_avatar",46,20,52,164),
MessageAvatar => ("message_avatar",35,16,60,165),
ProfileAvatar => ("profile_avatar",80,36,160,166),
BotAvatar => ("bot_avatar",80,36,160,167),
CreateAvatar => ("create_avatar",66,24,96,168),
PeopleAvatar => ("people_avatar",44,16,56,169),
GroupAvatar => ("group_avatar",30,16,56,170),
CallAvatar => ("call_avatar",52,20,100,171),
CardWidth => ("card_width",136,96,400,172),
CardHeight => ("card_height",114,80,320,173),
PipWidth => ("pip_width",640,200,7680,174),
PipHeight => ("pip_height",360,120,4320,175),
Menu => ("menu",14,8,36,176),
Me => ("me",16,8,36,177),
Section => ("section",13,8,36,178),
ChatName => ("chat_name",15,8,36,179),
ChatTime => ("chat_time",12,8,36,180),
Preview => ("preview",14,8,36,181),
Badge => ("badge",12,8,36,182),
Ring => ("ring",14,8,36,183),
Bar => ("bar",14,8,36,184),
SmallButton => ("small_button",12,8,36,185),
Error => ("error",14,8,36,186),
Empty => ("empty",14,8,36,187),
HeaderAction => ("header_action",14,8,36,188),
Title => ("title",17,8,36,189),
Status => ("status",13,8,36,190),
CallStatus => ("call_status",14,8,36,191),
Participant => ("participant",12,8,36,192),
Video => ("video",12,8,36,193),
Preset => ("preset",12,8,36,194),
Volume => ("volume",12,8,36,195),
Author => ("author",15,8,36,196),
BotTag => ("bot_tag",12,8,36,197),
Message => ("message",16,8,36,198),
Filename => ("filename",12,8,36,199),
Bytes => ("bytes",12,8,36,200),
BotButton => ("bot_button",12,8,36,201),
Time => ("time",12,8,36,202),
ComposerButton => ("composer_button",23,8,36,203),
Tab => ("tab",14,8,36,204),
Dialog => ("dialog",20,8,36,205),
People => ("people",15,8,36,206),
Login => ("login",14,8,36,207),
GroupInfo => ("group_info",12,8,36,208),
GroupAction => ("group_action",14,8,36,209),
Member => ("member",14,8,36,210),
Poll => ("poll",12,8,36,211),
BotAction => ("bot_action",14,8,36,212),
BotInfo => ("bot_info",12,8,36,213),
FieldLabel => ("field_label",12,8,36,214),
BotName => ("bot_name",16,8,36,215),
Token => ("token",14,8,36,216),
ProfileAction => ("profile_action",14,8,36,217),
Confirmation => ("confirmation",16,8,36,218),
Action => ("action",14,8,36,219),
Share => ("share",14,8,36,220),
ShareLabel => ("share_label",12,8,36,221),
Dropdown => ("dropdown",14,8,36,222),
Arrow => ("arrow",12,8,36,223),
About => ("about",20,8,36,224),
License => ("license",14,8,36,225),
Slider => ("slider",12,8,36,226),
Setting => ("setting",15,8,36,227),
Initials => ("initials",16,8,36,228),
Field => ("field",14,8,36,229),
Hint => ("hint",12,8,36,230),
AuthTitle => ("auth_title",23,8,36,231),
AuthAction => ("auth_action",16,8,36,232),
AuthText => ("auth_text",14,8,36,233),
AuthBack => ("auth_back",18,8,36,234),
Brand => ("brand",30,8,36,235),
Input => ("input",15,8,26,236),
Composer => ("composer",16,8,26,237),
Code => ("code",13,8,32,238),
Heading => ("heading",22,10,40,239),
Plus => ("plus",24,8,36,240),
}
#[derive(Clone, Copy, Debug)]
pub struct Metrics([u16; Metric::ALL.len()]);
impl Default for Metrics {
    fn default() -> Self {
        Self([0; Metric::ALL.len()])
    }
}
impl Metric {
    pub fn stepped(self, current: u16, up: bool) -> u16 {
        let (_, _, low, high, _) = self.spec();
        let delta = match self {
            Self::SettingsWidth | Self::SettingsHeight => 10,
            Self::CardWidth | Self::CardHeight => 5,
            _ => 1,
        };
        if up {
            current.saturating_add(delta)
        } else {
            current.saturating_sub(delta)
        }
        .clamp(low, high)
    }
}
impl Metrics {
    pub fn path() -> std::path::PathBuf {
        AppConfig::config_path().with_file_name("dev.json")
    }
    pub fn get(&self, key: Metric) -> f32 {
        let v = self.0[key as usize];
        f32::from(if v == 0 { key.spec().1 } else { v })
    }
    pub fn set(&mut self, key: Metric, value: u16) {
        let (_, default, min, max, _) = key.spec();
        let v = value.clamp(min, max);
        self.0[key as usize] = if v == default { 0 } else { v };
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut result = Self::default();
        if path.try_exists()? {
            let data: BTreeMap<String, u16> = serde_json::from_slice(&std::fs::read(path)?)?;
            for &key in Metric::ALL {
                if !matches!(key, Metric::PipWidth | Metric::PipHeight)
                    && let Some(v) = data.get(key.spec().0)
                {
                    result.set(key, *v);
                }
            }
        }
        Ok(result)
    }
    fn overrides(&self) -> BTreeMap<&'static str, u16> {
        Metric::ALL
            .iter()
            .filter_map(|&key| {
                let v = self.0[key as usize];
                (v != 0).then_some((key.spec().0, v))
            })
            .collect()
    }
    pub fn export(&self, path: &Path) -> io::Result<()> {
        let file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        serde_json::to_writer_pretty(
            &file,
            &serde_json::json!({"version":1,"platform":"desktop","values":self.overrides()}),
        )?;
        file.persist(path)?;
        Ok(())
    }
    pub fn import(path: &Path) -> io::Result<Self> {
        #[derive(serde::Deserialize)]
        struct Bundle {
            version: u8,
            platform: String,
            values: BTreeMap<String, u16>,
        }
        let data = std::fs::File::open(path)?;
        if data.metadata()?.len() > 65536 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bundle: Bundle = serde_json::from_reader(data)?;
        if bundle.version != 1 || !matches!(bundle.platform.as_str(), "android" | "desktop") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut result = Self::default();
        for &key in Metric::ALL {
            if !matches!(key, Metric::PipHeight | Metric::PipWidth)
                && let Some(n) = bundle.values.get(key.spec().0)
            {
                result.set(key, *n);
            }
        }
        Ok(result)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let data = self.overrides();
        if data.is_empty() {
            if path.try_exists()? {
                std::fs::remove_file(path)?;
            }
            return Ok(());
        }
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut temp, &data)?;
        temp.persist(path)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_format_and_bad_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.json");
        let mut metrics = Metrics::default();
        metrics.set(Metric::ChatAvatar, 52);
        metrics.export(&path).unwrap();
        assert_eq!(Metrics::import(&path).unwrap().get(Metric::ChatAvatar), 52.);
        std::fs::write(
            &path,
            r#"{"version":1,"platform":"android","values":{"chat_avatar":88,"unknown":9}}"#,
        )
        .unwrap();
        assert_eq!(Metrics::import(&path).unwrap().get(Metric::ChatAvatar), 64.);
        std::fs::write(&path, r#"{"version":2,"platform":"android","values":{}}"#).unwrap();
        assert!(Metrics::import(&path).is_err());
    }
    #[test]
    fn dev_steps_use_the_current_value_and_stop_at_limits() {
        for (metric, step) in [
            (Metric::SettingsWidth, 10),
            (Metric::SettingsHeight, 10),
            (Metric::CardWidth, 5),
            (Metric::CardHeight, 5),
            (Metric::Message, 1),
            (Metric::CallAvatar, 1),
        ] {
            let (_, default, low, high, _) = metric.spec();
            assert_eq!(metric.stepped(default + 1, true), default + 1 + step);
            assert_eq!(metric.stepped(default + 1, false), default + 1 - step);
            assert_eq!(metric.stepped(low, false), low);
            assert_eq!(metric.stepped(high, true), high);
        }
    }

    #[test]
    fn bad_overrides_are_preserved_for_explicit_reset() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dev.json");
        std::fs::write(&file, b"{").unwrap();
        assert!(Metrics::load(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"{");
    }
    #[test]
    fn reset_deletes_file_and_defaults_stay_implicit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dev.json");
        let mut m = Metrics::default();
        m.set(Metric::Message, 20);
        m.set(Metric::Preview, Metric::Preview.spec().1);
        m.save(&file).unwrap();
        assert_eq!(Metrics::load(&file).unwrap().get(Metric::Message), 20.);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("preview"));
        Metrics::default().save(&file).unwrap();
        assert!(!file.exists());
    }
}
