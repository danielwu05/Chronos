//! Hyprland whole-screen grayscale via `decoration:screen_shader`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::platform::ScreenShader;

pub struct LinuxScreenShader;

pub static LINUX_SCREEN_SHADER: LinuxScreenShader = LinuxScreenShader;

const SHADER_PREFIX: &str = "chronos-grayscale-";
const SHADER_SUFFIX: &str = ".frag";

/// Generates GLSL `#version 300 es` fragment shader source for Hyprland `screen_shader`
/// blending the original RGB with perceptual luma (`Rec. 709`) by `intensity` in `0.0..=1.0`.
pub fn build_grayscale_shader_source(intensity: f64) -> String {
    let clamped = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    format!(
        "#version 300 es\n\
         precision mediump float;\n\
         \n\
         in vec2 v_texcoord;\n\
         layout(location = 0) out vec4 fragColor;\n\
         \n\
         uniform sampler2D tex;\n\
         \n\
         void main() {{\n\
             vec4 pixColor = texture(tex, v_texcoord);\n\
             float gray = dot(pixColor.rgb, vec3(0.2126, 0.7152, 0.0722));\n\
             vec3 mixed = mix(pixColor.rgb, vec3(gray), {clamped:.4});\n\
             fragColor = vec4(mixed, pixColor.a);\n\
         }}\n"
    )
}

/// Builds the Hyprland Lua expression (`hyprctl eval`) to set `decoration:screen_shader`.
pub fn build_eval_screen_shader_lua(target_path: &str) -> String {
    let quoted = serde_json::to_string(target_path).unwrap_or_else(|_| "\"\"".to_string());
    format!("hl.config({{ decoration = {{ screen_shader = {quoted} }} }})")
}

/// Returns `true` when `hyprctl` exited cleanly without an error message in stdout.
pub fn is_hyprctl_output_ok(success: bool, stdout: &str) -> bool {
    if !success {
        return false;
    }
    let lower = stdout.to_lowercase();
    ![
        "err",
        "invalid",
        "can't",
        "cannot",
        "couldn't",
        "could not",
        "unknown",
        "failed",
        "not set",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Applies or clears `decoration:screen_shader` via `run_hyprctl`, preferring `eval` (Hyprland
/// 0.54+/Lua non-legacy parser) and falling back to `keyword` (legacy `hyprland.conf` parser).
fn set_screen_shader_with<F>(target_path: &str, run_hyprctl: &mut F) -> Result<(), String>
where
    F: FnMut(&[&str]) -> Result<(), String>,
{
    let lua = build_eval_screen_shader_lua(target_path);
    match run_hyprctl(&["eval", &lua]) {
        Ok(()) => Ok(()),
        Err(eval_err) => run_hyprctl(&["keyword", "decoration:screen_shader", target_path])
            .map_err(|kw_err| format!("{eval_err}; fallback keyword: {kw_err}")),
    }
}

/// Writes the `.frag` shader under `shader_dir` (or clears it when `intensity <= 0.001`)
/// and invokes `run_hyprctl` to update `decoration:screen_shader`.
///
/// Using an intensity-tagged filename (`chronos-grayscale-NNN.frag`) ensures Hyprland
/// sees a distinct path string at each ramp step and reloads without flashing color.
pub fn apply_grayscale_shader_with<F>(
    shader_dir: &Path,
    intensity: f64,
    mut run_hyprctl: F,
) -> Result<(), String>
where
    F: FnMut(&[&str]) -> Result<(), String>,
{
    let clamped = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if clamped <= 0.001 {
        set_screen_shader_with("", &mut run_hyprctl)?;
        cleanup_old_shaders(shader_dir, None);
        return Ok(());
    }

    std::fs::create_dir_all(shader_dir)
        .map_err(|e| format!("falha ao criar diretório de shader: {e}"))?;

    let pct = (clamped * 100.0).round().clamp(1.0, 100.0) as u32;
    let file_name = format!("{SHADER_PREFIX}{pct:03}{SHADER_SUFFIX}");
    let frag_path = shader_dir.join(&file_name);
    let source = build_grayscale_shader_source(clamped);
    std::fs::write(&frag_path, source)
        .map_err(|e| format!("falha ao gravar shader {}: {e}", frag_path.display()))?;

    let path_str = frag_path
        .to_str()
        .ok_or_else(|| "caminho do shader inválido (UTF-8)".to_string())?;
    set_screen_shader_with(path_str, &mut run_hyprctl)?;
    cleanup_old_shaders(shader_dir, Some(&frag_path));
    Ok(())
}

fn cleanup_old_shaders(shader_dir: &Path, keep: Option<&Path>) {
    if let Ok(entries) = std::fs::read_dir(shader_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if keep.is_some_and(|k| p == k) {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(SHADER_PREFIX) && name.ends_with(SHADER_SUFFIX) {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

fn default_shader_dir() -> PathBuf {
    crate::profile::data_dir().join("shaders")
}

fn resolve_xdg_runtime_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    #[cfg(unix)]
    {
        let uid = unsafe { libc::geteuid() };
        let candidate = PathBuf::from(format!("/run/user/{uid}"));
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// Parses `hyprctl instances -j` output and returns the most recent instance signature.
pub fn parse_hyprland_instance_from_json(bytes: &[u8]) -> Option<String> {
    let arr = serde_json::from_slice::<Vec<serde_json::Value>>(bytes).ok()?;
    arr.into_iter()
        .max_by_key(|v| v.get("time").and_then(|t| t.as_i64()).unwrap_or(0))
        .and_then(|v| {
            v.get("instance")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
}

/// Returns `HYPRLAND_INSTANCE_SIGNATURE` from the process env or discovers an active
/// Hyprland instance from `$XDG_RUNTIME_DIR/hypr` (needed when `chronos_proxy` starts
/// at `default.target` before Hyprland imports its env into `systemd --user`).
fn resolve_hyprland_instance() -> Option<String> {
    if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        let trimmed = sig.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let runtime = resolve_xdg_runtime_dir()?;
    if !runtime.join("hypr").is_dir() {
        return None;
    }
    let out = Command::new("hyprctl")
        .env("XDG_RUNTIME_DIR", &runtime)
        .args(["instances", "-j"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_hyprland_instance_from_json(&out.stdout)
}

fn run_real_hyprctl(args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new("hyprctl");
    if let Some(runtime) = resolve_xdg_runtime_dir() {
        cmd.env("XDG_RUNTIME_DIR", runtime);
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .is_none_or(|v| v.is_empty())
    {
        if let Some(sig) = resolve_hyprland_instance() {
            cmd.env("HYPRLAND_INSTANCE_SIGNATURE", sig);
        }
    }
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("hyprctl falhou: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !is_hyprctl_output_ok(out.status.success(), &stdout) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "hyprctl retornou erro ({}): {} {}",
            out.status,
            stdout.trim(),
            stderr.trim()
        ));
    }
    Ok(())
}

impl ScreenShader for LinuxScreenShader {
    fn is_supported(&self) -> bool {
        super::which("hyprctl") && resolve_hyprland_instance().is_some()
    }

    fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
        if !self.is_supported() {
            return Err("Hyprland não detectado".to_string());
        }
        apply_grayscale_shader_with(&default_shader_dir(), intensity, run_real_hyprctl)
    }

    fn clear(&self) -> Result<(), String> {
        self.set_grayscale(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_shader_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "chronos_shader_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn shader_source_clamps_and_renders_blend() {
        let full = build_grayscale_shader_source(1.5);
        assert!(full.contains("#version 300 es"));
        assert!(full.contains("mix(pixColor.rgb, vec3(gray), 1.0000)"));

        let half = build_grayscale_shader_source(0.5);
        assert!(half.contains("mix(pixColor.rgb, vec3(gray), 0.5000)"));

        let nan = build_grayscale_shader_source(f64::NAN);
        assert!(nan.contains("mix(pixColor.rgb, vec3(gray), 0.0000)"));
    }

    #[test]
    fn hyprctl_output_checker_catches_non_legacy_parser_and_errors() {
        assert!(is_hyprctl_output_ok(true, "ok\n"));
        assert!(is_hyprctl_output_ok(true, ""));
        assert!(!is_hyprctl_output_ok(
            true,
            "keyword can't work with non-legacy parsers. Use eval.\n"
        ));
        assert!(!is_hyprctl_output_ok(true, "Invalid request\n"));
        assert!(!is_hyprctl_output_ok(true, "Unknown command\n"));
        assert!(!is_hyprctl_output_ok(true, "err: syntax error\n"));
        assert!(!is_hyprctl_output_ok(false, "ok"));
    }

    #[test]
    fn parses_latest_hyprland_instance_from_json() {
        let json = br#"[
            {"instance":"old_100","time":100,"pid":10,"wl_socket":"wayland-0"},
            {"instance":"new_200","time":200,"pid":20,"wl_socket":"wayland-1"}
        ]"#;
        assert_eq!(
            parse_hyprland_instance_from_json(json).as_deref(),
            Some("new_200")
        );
        assert_eq!(parse_hyprland_instance_from_json(b"[]"), None);
        assert_eq!(parse_hyprland_instance_from_json(b"bad"), None);
    }

    #[test]
    fn apply_shader_uses_eval_writes_file_cleans_old_steps_and_falls_back_to_keyword() {
        let dir = temp_shader_dir("apply");
        let mut calls: Vec<Vec<String>> = Vec::new();

        // 1. Primary path: `hyprctl eval` succeeds (Hyprland 0.54+/0.56+ Lua config).
        apply_grayscale_shader_with(&dir, 0.5, |args| {
            calls.push(args.iter().map(|s| s.to_string()).collect());
            Ok(())
        })
        .unwrap();

        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0][0], "eval");
        assert!(calls[0][1].starts_with("hl.config({ decoration = { screen_shader = "));
        assert!(calls[0][1].contains("chronos-grayscale-050.frag"));
        let first_path = dir.join("chronos-grayscale-050.frag");
        assert!(first_path.is_file());
        let content = std::fs::read_to_string(&first_path).unwrap();
        assert!(content.contains("0.5000"));

        // 2. Advancing intensity creates the new file and removes the old step file.
        apply_grayscale_shader_with(&dir, 1.0, |args| {
            calls.push(args.iter().map(|s| s.to_string()).collect());
            Ok(())
        })
        .unwrap();

        assert_eq!(calls.len(), 2);
        let second_path = dir.join("chronos-grayscale-100.frag");
        assert!(second_path.is_file());
        assert!(!first_path.exists());

        // 3. Zero intensity clears via `eval` with empty screen_shader and cleans up .frag files.
        apply_grayscale_shader_with(&dir, 0.0, |args| {
            calls.push(args.iter().map(|s| s.to_string()).collect());
            Ok(())
        })
        .unwrap();

        assert_eq!(
            calls[2],
            vec![
                "eval".to_string(),
                r#"hl.config({ decoration = { screen_shader = "" } })"#.to_string(),
            ]
        );
        assert!(!second_path.exists());

        // 4. Legacy Hyprland fallback: if `eval` fails, falls back to `keyword`.
        let mut fallback_calls: Vec<Vec<String>> = Vec::new();
        apply_grayscale_shader_with(&dir, 0.75, |args| {
            fallback_calls.push(args.iter().map(|s| s.to_string()).collect());
            if args[0] == "eval" {
                Err("invalid request".to_string())
            } else {
                Ok(())
            }
        })
        .unwrap();

        assert_eq!(fallback_calls.len(), 2);
        assert_eq!(fallback_calls[0][0], "eval");
        assert_eq!(fallback_calls[1][0], "keyword");
        assert_eq!(fallback_calls[1][1], "decoration:screen_shader");
        assert!(fallback_calls[1][2].ends_with("chronos-grayscale-075.frag"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "live Hyprland test: applies grayscale shader for 3s then restores empty shader"]
    fn live_hyprland_grayscale_roundtrip() {
        struct RestoreGuard;
        impl Drop for RestoreGuard {
            fn drop(&mut self) {
                let _ = LINUX_SCREEN_SHADER.clear();
            }
        }
        let _guard = RestoreGuard;
        assert!(
            LINUX_SCREEN_SHADER.is_supported(),
            "Hyprland not detected"
        );

        // Verify instance discovery works even when HYPRLAND_INSTANCE_SIGNATURE is absent
        // (simulating chronos-proxy.service starting before Hyprland).
        let inst_out = Command::new("hyprctl")
            .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
            .args(["instances", "-j"])
            .output()
            .expect("hyprctl instances -j");
        assert!(inst_out.status.success());
        assert!(
            parse_hyprland_instance_from_json(&inst_out.stdout).is_some(),
            "failed discovering Hyprland instance without HYPRLAND_INSTANCE_SIGNATURE"
        );

        LINUX_SCREEN_SHADER
            .set_grayscale(0.5)
            .expect("set_grayscale failed");

        let opt = Command::new("hyprctl")
            .args(["getoption", "decoration:screen_shader"])
            .output()
            .expect("hyprctl getoption");
        let opt_str = String::from_utf8_lossy(&opt.stdout);
        eprintln!("getoption = {opt_str}");
        assert!(
            opt_str.contains("chronos-grayscale-050.frag"),
            "screen_shader was not set: {opt_str}"
        );

        std::thread::sleep(std::time::Duration::from_secs(3));

        LINUX_SCREEN_SHADER.clear().expect("clear failed");
        let opt_after = Command::new("hyprctl")
            .args(["getoption", "decoration:screen_shader"])
            .output()
            .expect("hyprctl getoption after");
        let opt_after_str = String::from_utf8_lossy(&opt_after.stdout);
        eprintln!("getoption_after = {opt_after_str}");
        assert!(
            !opt_after_str.contains("chronos-grayscale"),
            "screen_shader was not cleared: {opt_after_str}"
        );
    }
}
