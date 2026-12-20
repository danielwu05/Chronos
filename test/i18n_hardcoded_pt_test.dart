// Teste ADVERSARIAL de i18n (Claude, 12/12): reprova texto em português escrito direto no código de tela
// (fora do ARB). Com o app em inglês/chinês, esses textos aparecem em português.
// Para consertar: mover o texto para lib/l10n/app_pt.arb e usar tr.<chave>. NÃO aumente a lista de
// exceções para o teste passar — só entram aqui telas que o usuário final nunca vê.
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

/// Arquivos que só aparecem no perfil dev (painel de testes) ou só em log.
const _allowedFiles = <String>{
  'lib/widgets/db_test_panel.dart',
};

/// Propriedades/construtores que mostram texto ao usuário.
final _uiString = RegExp(
  r'''(?:\bText\(|\b(?:title|label|summary|message|hintText|labelText|helperText|tooltip|semanticsLabel|content)\s*:)\s*(?:const\s+)?(?:Text\()?\s*'([^'\n]*)'|(?:\bText\(|\b(?:title|label|summary|message|hintText|labelText|helperText|tooltip|semanticsLabel|content)\s*:)\s*(?:const\s+)?(?:Text\()?\s*"([^"\n]*)"''',
);

/// Sinais de português: acentos/cedilha ou palavras comuns sem acento.
final _portuguese = RegExp(
  r'[ãõçáéíóúâêôàÃÕÇÁÉÍÓÚÂÊÔ]|\b(?:Buscar|Salvar|Cancelar|Remover|Adicionar|Fechar|Abrir|Ativar|Desativar|dias?|Hoje|Ontem|Erro|Regra|Bloqueado|Senha|Aparelho)\b',
);

void main() {
  test('nenhum texto de tela em português fora do ARB', () {
    final offenders = <String>[];
    final files = Directory('lib')
        .listSync(recursive: true)
        .whereType<File>()
        .where((f) => f.path.endsWith('.dart'))
        .where((f) => !f.path.startsWith('lib/l10n/') && !f.path.startsWith('lib/src/rust/'))
        .where((f) => !_allowedFiles.contains(f.path));
    for (final file in files) {
      final lines = file.readAsLinesSync();
      for (var i = 0; i < lines.length; i++) {
        final line = lines[i];
        final trimmed = line.trimLeft();
        if (trimmed.startsWith('//') || trimmed.startsWith('///')) continue;
        if (line.contains('debugPrint(') || line.contains('log(') || line.contains('developer.log')) continue;
        for (final m in _uiString.allMatches(line)) {
          final text = m.group(1) ?? m.group(2) ?? '';
          if (_portuguese.hasMatch(text)) {
            offenders.add('${file.path}:${i + 1}: $text');
          }
        }
      }
    }
    expect(offenders, isEmpty,
        reason: 'Textos de tela fixos em português (mover para app_pt.arb):\n${offenders.join('\n')}');
  });

  test('o próprio verificador acha um texto fixo (controle)', () {
    const sample = "      child: Text('Buscar símbolo...'),";
    final m = _uiString.firstMatch(sample);
    expect(m, isNotNull);
    expect(_portuguese.hasMatch(m!.group(1)!), isTrue);
    const ok = "      child: Text(tr.buscarSimbolo),";
    expect(_uiString.hasMatch(ok), isFalse);
  });
}
