#!/usr/bin/env bash
# Só prepara o rascunho. A publicação da release é feita por uma pessoa no GitHub.
set -euo pipefail

: "${TAG:?}" "${VERSION:?}" "${GITHUB_REPOSITORY:?}"
if [[ ! "$TAG" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || [[ "$TAG" != "v$VERSION" ]]; then
  echo '::error::Tag inválida ou diferente da versão do MSI.'
  exit 1
fi

assets=("target/msi/argos-client-$VERSION.msi" target/msi/argos-update.json target/msi/argos-update.json.sig)
for asset in "${assets[@]}"; do
  if [[ ! -s "$asset" ]]; then
    echo "::error::Artefato ausente ou vazio: $asset"
    exit 1
  fi
done

# A listagem distingue ausência de release de falha de autenticação/rede. Uma
# falha da API nunca é tratada como autorização para criar ou sobrescrever.
existing=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases" \
  --jq ".[] | select(.tag_name == \"$TAG\") | [.draft, .prerelease] | @tsv")
if [[ -z "$existing" ]]; then
  gh release create "$TAG" --repo "$GITHUB_REPOSITORY" --verify-tag \
    --draft --title "$TAG" --generate-notes
elif [[ "$existing" != $'true\tfalse' ]]; then
  echo '::error::A release já foi publicada ou é pré-release; não será alterada. Use uma versão nova.'
  exit 1
fi

# --clobber é permitido somente no rascunho, para retomar um upload incompleto.
# Se o upload falhar, a release continua em rascunho; não existe publicação aqui.
gh release upload "$TAG" --repo "$GITHUB_REPOSITORY" --clobber "${assets[@]}"

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  {
    printf '### Release %s preparada em rascunho\n\n' "$TAG"
    printf 'MSI, manifesto e assinatura anexados. Confira os arquivos em [Releases](https://github.com/%s/releases) e publique manualmente.\n\n' "$GITHUB_REPOSITORY"
    printf 'SHA-256 do MSI: `%s`\n' "$(sha256sum "${assets[0]}" | cut -d' ' -f1)"
  } >> "$GITHUB_STEP_SUMMARY"
fi
