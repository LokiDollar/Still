use crate::engine::Config;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum RateControl {
    #[default]
    Vbr,
    Cbr,
    Cqp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Quality {
    pub rate: RateControl,
    pub qp: u32,
    // Zero follows the target instead of keeping an old, higher ceiling.
    pub peak_mbps: u32,
    pub keyframe_ms: u32,
    pub speed: usize,
    pub nv_preset: u8,
    pub high_quality: bool,
    pub multipass: usize,
    pub b_frames: u32,
    pub lookahead: bool,
    pub spatial_aq: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            rate: RateControl::Vbr,
            qp: 20,
            peak_mbps: 0,
            keyframe_ms: 500,
            speed: 0,
            nv_preset: 3,
            high_quality: false,
            multipass: 0,
            b_frames: 0,
            lookahead: false,
            spatial_aq: false,
        }
    }
}

impl Quality {
    pub fn normalize(&mut self, target: u32) {
        self.qp = self.qp.clamp(1, 51);
        if self.peak_mbps <= target || self.peak_mbps > 100 {
            self.peak_mbps = 0;
        }
        if !matches!(self.keyframe_ms, 500 | 1000 | 2000) {
            self.keyframe_ms = 500;
        }
        self.speed = self.speed.min(2);
        self.nv_preset = self.nv_preset.clamp(1, 7);
        self.multipass = self.multipass.min(2);
        self.b_frames = self.b_frames.min(2);
    }
}

impl Config {
    pub fn quality_label(&self) -> &'static str {
        match self.quality.rate {
            RateControl::Vbr => "VBR",
            RateControl::Cbr => "CBR",
            RateControl::Cqp if self.encoder == 4 && self.codec == 2 => "CRF",
            RateControl::Cqp => "CQP",
        }
    }

    pub fn rate_summary(&self) -> String {
        if self.quality.rate == RateControl::Cqp {
            format!("{} {}", self.quality_label(), self.quality.qp)
        } else {
            format!("{} Mbps", self.mbps)
        }
    }

    pub fn peak_mbps(&self) -> u32 {
        self.quality.peak_mbps.max(self.mbps)
    }

    pub fn encoding_args(&self, cmd: &mut Command, enc: &str, fps: u32) {
        let q = &self.quality;
        let gop = (fps * q.keyframe_ms / 1000).max(1);
        let mut b_frames = 0;
        cmd.args(["-c:v", enc]);
        if enc.ends_with("_nvenc") {
            let explicit = self.encoder == 1;
            let preset = if explicit {
                q.nv_preset
            } else {
                [3, 4, 5][q.speed]
            };
            let hq = if explicit {
                q.high_quality
            } else {
                q.speed > 0
            };
            let bitrate_mode = q.rate != RateControl::Cqp;
            let lookahead = if explicit && hq && bitrate_mode && q.lookahead {
                (fps / 2).min(16)
            } else {
                0
            };
            if explicit && hq {
                b_frames = q.b_frames.min(gop - 1);
            }
            cmd.args([
                "-preset",
                &format!("p{preset}"),
                "-tune",
                if hq { "hq" } else { "ll" },
            ]);
            cmd.args(["-rc-lookahead", &lookahead.to_string()]);
            if b_frames == 0 && lookahead == 0 {
                cmd.args(["-zerolatency", "1", "-delay", "0"]);
            }
            if explicit && bitrate_mode {
                cmd.args(["-multipass", ["disabled", "qres", "fullres"][q.multipass]]);
                if q.spatial_aq {
                    cmd.args(["-spatial-aq", "1"]);
                }
            }
            cmd.args([
                "-rc",
                match q.rate {
                    RateControl::Cbr => "cbr",
                    RateControl::Vbr => "vbr",
                    RateControl::Cqp => "constqp",
                },
            ]);
        } else if enc.ends_with("_amf") {
            cmd.args(["-quality", ["speed", "balanced", "quality"][q.speed]]);
            cmd.args([
                "-rc",
                match q.rate {
                    RateControl::Cbr => "cbr",
                    RateControl::Vbr => "vbr_peak",
                    RateControl::Cqp => "cqp",
                },
            ]);
        } else if enc.ends_with("_qsv") {
            cmd.args(["-preset", ["fast", "medium", "slow"][q.speed]]);
        } else if enc == "libaom-av1" {
            cmd.args([
                "-usage",
                "realtime",
                "-cpu-used",
                ["8", "7", "6"][q.speed],
                "-lag-in-frames",
                "0",
            ]);
        } else {
            cmd.args(["-preset", ["ultrafast", "veryfast", "medium"][q.speed]]);
            // Replay can start at any keyframe. Exclude references to a
            // previous fragment and avoid the software preset's long queue.
            cmd.args(["-tune", "zerolatency"]);
            if enc == "libx265" {
                cmd.args(["-x265-params", "open-gop=0"]);
            }
        }
        let bitrate = format!("{}M", self.mbps);
        match q.rate {
            RateControl::Cqp => {
                let qp = q.qp.to_string();
                cmd.args(["-b:v", "0"]);
                if enc.ends_with("_amf") {
                    cmd.args(["-qp_i", &qp, "-qp_p", &qp]);
                } else if enc.ends_with("_qsv") {
                    cmd.args(["-q:v", &qp]);
                } else if enc == "libaom-av1" {
                    cmd.args(["-crf", &qp]);
                } else {
                    cmd.args(["-qp", &qp]);
                }
            }
            RateControl::Cbr => {
                cmd.args([
                    "-b:v", &bitrate, "-minrate", &bitrate, "-maxrate", &bitrate, "-bufsize",
                    &bitrate,
                ]);
            }
            RateControl::Vbr => {
                let peak = format!("{}M", self.peak_mbps());
                cmd.args(["-b:v", &bitrate]);
                // Quick Sync selects CBR when the target and maximum match.
                if !enc.ends_with("_qsv") || self.peak_mbps() > self.mbps {
                    cmd.args(["-maxrate", &peak, "-bufsize", &peak]);
                }
            }
        }
        cmd.args(["-g", &gop.to_string(), "-bf", &b_frames.to_string()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(config: &Config, encoder: &str) -> String {
        let mut cmd = Command::new("ffmpeg");
        config.encoding_args(&mut cmd, encoder, 60);
        cmd.get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn legacy_settings_keep_capture_dimensions_and_low_latency() {
        let c: Config = serde_json::from_str(r#"{"mbps":17,"height":900,"fps":59}"#).unwrap();
        assert_eq!((c.mbps, c.height, c.fps), (17, 900, 59));
        let line = args(&c, "h264_nvenc");
        for part in [
            "-preset p3",
            "-tune ll",
            "-zerolatency 1",
            "-maxrate 17M",
            "-g 30 -bf 0",
        ] {
            assert!(line.contains(part), "{line}");
        }
    }

    #[test]
    fn peak_tracks_the_target_until_explicitly_raised() {
        let mut c = Config::default();
        c.quality.peak_mbps = 24;
        c.quality.normalize(c.mbps);
        assert_eq!(c.peak_mbps(), 24);
        c.mbps = 25;
        c.quality.normalize(c.mbps);
        assert_eq!(c.peak_mbps(), 25);
        c.mbps = 8;
        assert_eq!(c.peak_mbps(), 8);
        assert!(!args(&c, "h264_qsv").contains("-maxrate"));
        c.quality.peak_mbps = 12;
        assert!(args(&c, "h264_qsv").contains("-maxrate 12M"));
    }

    #[test]
    fn changing_modes_removes_incompatible_options() {
        let mut c = Config {
            encoder: 1,
            quality: Quality {
                peak_mbps: 20,
                keyframe_ms: 2000,
                nv_preset: 5,
                high_quality: true,
                multipass: 2,
                lookahead: true,
                spatial_aq: true,
                b_frames: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let vbr = args(&c, "h264_nvenc");
        for part in [
            "-preset p5",
            "-tune hq",
            "-multipass fullres",
            "-rc-lookahead 16",
            "-rc vbr",
            "-maxrate 20M",
            "-g 120 -bf 2",
        ] {
            assert!(vbr.contains(part), "{vbr}");
        }
        assert!(!vbr.contains("-zerolatency"));
        c.quality.rate = RateControl::Cbr;
        let cbr = args(&c, "h264_nvenc");
        assert!(cbr.contains("-rc cbr -b:v 10M -minrate 10M -maxrate 10M"));
        c.quality.rate = RateControl::Cqp;
        let cqp = args(&c, "h264_nvenc");
        assert!(cqp.contains("-rc constqp -b:v 0 -qp 20"));
        for part in ["-maxrate", "-bufsize", "-multipass", "-spatial-aq"] {
            assert!(!cqp.contains(part), "{cqp}");
        }
        assert!(args(&c, "hevc_amf").contains("-rc cqp -b:v 0 -qp_i 20 -qp_p 20"));
        assert!(args(&c, "av1_qsv").contains("-q:v 20"));
        assert!(args(&c, "libaom-av1").contains("-crf 20"));
        c.quality.high_quality = false;
        assert!(args(&c, "hevc_nvenc").contains("-bf 0"));
    }
}
