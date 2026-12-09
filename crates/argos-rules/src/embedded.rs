//! Sinais gerais reconhecidos por processo, para quando o cliente não tem nenhuma
//! blacklist válida (`PT-PD-13`). Em uso normal estas regras chegam pela API.
//!
//! Cópia dos itens 402, 403 e 414 do catálogo do argos-backend
//! (`V3__load_blacklist_catalog.sql`). Se o catálogo mudar, atualizar aqui.

use std::sync::LazyLock;

use serde_json::{Map, Value, json};

static ITEMS: LazyLock<[(&str, Value); 3]> = LazyLock::new(|| {
    [
        (
            "Acesso remoto",
            json!({
                "process_names": [
                    "AnyDesk.exe", "TeamViewer.exe", "rustdesk.exe", "remoting_host.exe",
                    "parsecd.exe", "vncviewer.exe", "winvnc.exe", "tvnserver.exe",
                    "uvnc_service.exe"
                ],
                "signers": [
                    "AnyDesk Software GmbH", "philandro Software GmbH",
                    "TeamViewer Germany GmbH", "Parsec Cloud, Inc."
                ]
            }),
        ),
        (
            "Máquina virtual",
            json!({
                "process_names": [
                    "VirtualBox.exe", "VirtualBoxVM.exe", "vmware.exe", "vmplayer.exe",
                    "vmware-vmx.exe", "vmconnect.exe", "vmwp.exe", "qemu-system-x86_64.exe",
                    "qemu-system-i386.exe", "WindowsSandbox.exe", "WindowsSandboxClient.exe"
                ]
            }),
        ),
        (
            "Navegador não suportado",
            json!({
                "process_names": ["firefox.exe", "opera.exe"],
                "original_names": ["firefox.exe", "Opera.exe"]
            }),
        ),
    ]
});

/// Nome do sinal geral embutido que bate com os dados do processo.
pub(crate) fn matching(data: &Map<String, Value>) -> Option<&'static str> {
    ITEMS
        .iter()
        .find(|(_, rules)| crate::process_matches(data, rules))
        .map(|(name, _)| *name)
}
