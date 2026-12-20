// PGJ-2: num filho no controle parental o diálogo do Anti-Burla pede a senha do responsável (sem desafio).
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      home: Scaffold(body: child),
    );

const _child = OnboardingStateDto(
  isOnboarded: true,
  appMode: 'PARENTAL',
  deviceRole: 'CHILD',
  deviceId: 'C1',
  pairingCode: 'P1',
  isPaired: true,
  pairingPayloadQr: '',
);

AntiCheatDialog _dialog({
  required bool requiresGuardian,
  required String mode,
  required List<String> sent,
  bool accept = true,
}) =>
    AntiCheatDialog(
      onStateChanged: () {},
      isAndroidOverride: true,
      getAntiCheatStateOverride: () async => AntiCheatStateDto(
        isActive: true,
        mode: mode,
        nukeRemainingSeconds: mode == 'NUKE' ? 600 : 0,
        challengeText: 'Texto do desafio',
      ),
      getOnboardingStateOverride: () async => _child,
      antiCheatRequiresGuardianOverride: () async => requiresGuardian,
      disableAntiCheatWithGuardianOverride: ({required password}) async {
        sent.add(password);
        return ActionFeedback(success: accept, message: accept ? 'ok' : 'Senha do responsável incorreta.');
      },
      disableAntiCheatOverride: ({required verificationToken}) async =>
          const ActionFeedback(success: true, message: 'ok'),
      deactivateAndroidDeviceAdminOverride: () async => true,
    );

void main() {
  testWidgets('filho parental: sem desafio; senha do responsável desliga', (tester) async {
    final sent = <String>[];
    await tester.pumpWidget(_wrap(_dialog(requiresGuardian: true, mode: 'CHALLENGE', sent: sent)));
    await tester.pumpAndSettle();
    expect(find.text('Texto do desafio'), findsNothing, reason: 'desafio do filho não aparece');
    expect(find.byKey(const Key('ab_guardian_password')), findsOneWidget);
    final btn = find.byKey(const Key('ab_guardian_unlock'));
    expect(tester.widget<ButtonStyleButton>(btn).onPressed, isNull, reason: 'vazio: botão desligado');
    await tester.enterText(find.byKey(const Key('ab_guardian_password')), 'senha-do-pai');
    await tester.pump();
    final field = tester.widget<TextField>(find.byKey(const Key('ab_guardian_password')));
    expect(field.obscureText, isTrue);
    await tester.tap(btn);
    await tester.pumpAndSettle();
    expect(sent, ['senha-do-pai']);
  });

  testWidgets('filho parental: senha errada mostra o erro e não fecha', (tester) async {
    final sent = <String>[];
    await tester.pumpWidget(_wrap(_dialog(requiresGuardian: true, mode: 'CHALLENGE', sent: sent, accept: false)));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('ab_guardian_password')), 'errada');
    await tester.pump();
    await tester.tap(find.byKey(const Key('ab_guardian_unlock')));
    await tester.pumpAndSettle();
    expect(find.text('Senha do responsável incorreta.'), findsOneWidget);
    expect(find.byKey(const Key('ab_guardian_password')), findsOneWidget);
  });

  testWidgets('fora do parental: continua o desafio de digitação', (tester) async {
    await tester.pumpWidget(_wrap(_dialog(requiresGuardian: false, mode: 'CHALLENGE', sent: [])));
    await tester.pumpAndSettle();
    expect(find.text('Texto do desafio'), findsOneWidget);
    expect(find.byKey(const Key('ab_guardian_password')), findsNothing);
  });

  testWidgets('Nuke num filho parental: nem a senha aparece (cronômetro)', (tester) async {
    await tester.pumpWidget(_wrap(_dialog(requiresGuardian: true, mode: 'NUKE', sent: [])));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('ab_guardian_password')), findsNothing);
  });
}
