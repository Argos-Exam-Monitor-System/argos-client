//! Tarefa agendada que roda o atualizador (SPEC-015, P-22).
//!
//! O MSI chama `argos-update.exe --instalar-tarefa`, que registra a tarefa pelo
//! `schtasks /Create /XML`. O XML, em vez das opções do `schtasks`, permite rodar com o
//! notebook na bateria, não abrir uma segunda volta enquanto a primeira roda e limitar o
//! tempo de cada volta.

/// Nome da tarefa no Agendador de Tarefas.
pub const TASK_NAME: &str = r"\ARGOS\Atualizar";

/// XML da tarefa: gatilho no logon de qualquer usuário, como SYSTEM (`S-1-5-18`).
pub fn task_xml(updater: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Procura e instala a versão nova do cliente ARGOS no login.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Sistema">
      <UserId>S-1-5-18</UserId>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT1H</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Sistema">
    <Exec>
      <Command>"{}"</Command>
    </Exec>
  </Actions>
</Task>
"#,
        escape(updater)
    )
}

/// O `schtasks` lê o XML em UTF-16 com BOM.
pub fn utf16_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_runs_as_system_at_any_logon_even_on_battery() {
        let xml = task_xml(r"C:\Program Files\ARGOS & Cia\argos-update.exe");
        assert!(
            xml.contains(
                r#"<Command>"C:\Program Files\ARGOS &amp; Cia\argos-update.exe"</Command>"#
            )
        );
        assert!(xml.contains("<UserId>S-1-5-18</UserId>"));
        // Sem usuário no gatilho: vale para o logon de qualquer um.
        let trigger =
            &xml[xml.find("<LogonTrigger>").unwrap()..xml.find("</LogonTrigger>").unwrap()];
        assert!(!trigger.contains("UserId"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    }

    #[test]
    fn the_file_is_utf16_with_bom() {
        assert_eq!(utf16_with_bom("Aé"), [0xFF, 0xFE, b'A', 0, 0xE9, 0]);
    }
}
