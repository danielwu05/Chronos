// W-RELEASE-AS-DEV (Claude 18/12): no Windows o release roda de %ProgramFiles%\Chronos\ (chronos.iss DefaultDirName={autopf}\Chronos);
// antes só os caminhos do Linux contavam como "instalado" → o release do W se dizia build de desenvolvimento e nunca se atualizava.
import 'package:chronos_app/services/app_version.dart';
import 'package:flutter_test/flutter_test.dart';

const _env = {
  'ProgramFiles': r'C:\Program Files',
  'ProgramFiles(x86)': r'C:\Program Files (x86)',
};

bool _win(String exe, {Map<String, String> env = _env}) =>
    isRunningFromInstallRoot(executablePath: exe, isWindowsOverride: true, environmentOverride: env);

void main() {
  group('Windows', () {
    test('release instalado em Program Files conta', () {
      expect(_win(r'C:\Program Files\Chronos\chronos_app.exe'), isTrue);
    });
    test('maiúsculas/minúsculas diferentes contam', () {
      expect(_win(r'c:\PROGRAM FILES\chronos\chronos_app.exe'), isTrue);
    });
    test('Program Files (x86) conta', () {
      expect(_win(r'C:\Program Files (x86)\Chronos\chronos_app.exe'), isTrue);
    });
    test('separador / conta', () {
      expect(_win('C:/Program Files/Chronos/chronos_app.exe'), isTrue);
    });
    test('variável de ambiente com barra no fim conta', () {
      expect(_win(r'C:\Program Files\Chronos\chronos_app.exe', env: {'ProgramFiles': 'C:\\Program Files\\'}), isTrue);
    });
    test('pasta parecida que não é a nossa não conta', () {
      expect(_win(r'C:\Program Files\ChronosX\chronos_app.exe'), isFalse);
      expect(_win(r'C:\Program Files\Chronos-old\chronos_app.exe'), isFalse);
    });
    test('cópia em Downloads não conta', () {
      expect(_win(r'C:\Users\daniel\Downloads\Chronos\chronos_app.exe'), isFalse);
    });
    test('build dev do W não conta', () {
      expect(_win(r'C:\src\chronos\build\windows\x64\runner\Release\chronos_app.exe'), isFalse);
    });
    test('sem ProgramFiles no ambiente não conta (e não quebra)', () {
      expect(_win(r'C:\Program Files\Chronos\chronos_app.exe', env: const {}), isFalse);
    });
    test('caminho do Linux não conta no Windows', () {
      expect(_win('/usr/local/lib/chronos/bundle/chronos_app', env: _env), isFalse);
    });
  });

  group('Linux (sem regressão)', () {
    test('bundle protegido conta', () {
      expect(
          isRunningFromInstallRoot(
              executablePath: '/usr/local/lib/chronos/bundle/chronos_app', isWindowsOverride: false),
          isTrue);
    });
    test('install root do usuário conta', () {
      expect(
          isRunningFromInstallRoot(
              executablePath: '/home/u/.local/share/chronos/app/current/chronos_app',
              homeOverride: '/home/u',
              isWindowsOverride: false),
          isTrue);
    });
    test('Program Files não conta no Linux', () {
      expect(
          isRunningFromInstallRoot(
              executablePath: r'C:\Program Files\Chronos\chronos_app.exe',
              isWindowsOverride: false,
              environmentOverride: _env),
          isFalse);
    });
  });
}
