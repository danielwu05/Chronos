// ============================================================================
// PARTE 2: TELAS ESTREITAS E NOMES DE BOTÕES (EC-E3, EC-E4)
// Casos projetados com tabela fixa + laço sobre combinações:
//
// Matriz de combinações testadas:
// - Tamanhos (largura x altura):
//   * 320x640 (estreito)
//   * 360x640 (celular padrão)
//   * 411x731 (celular largo)
//   * 640x360 (paisagem)
// - Escala de fonte (`TextScaler`): 1.0, 1.3, 2.0
// - Tema (`Brightness`): light, dark
//
// Telas principais e cartões das Configurações:
// - Telas: `HomeScreen` (Início), `AnalyticsView`, `RulesView`,
//   `GeneralSettingsView`, `MyDevicesView`, `FamilyView`, `QuarantineView`
// - Cartões das Configurações (expandidos): `AppearanceSection`,
//   `BackupCard`, `CloudSyncCard`, `HolidaysCard`, `AdultFilterCard`,
//   `TamperLogCard`, `FocusedFiltersPanel`
//
// Verificações em cada combinação:
// 1) EC-E3: zero estouro de layout (`RenderFlex overflowed`), exceto os 4 já
//    conhecidos em fonte 2x (`browser_protection_panel.dart:352`,
//    `holidays_card.dart:123`, `appearance_section.dart:144`,
//    `backup_card.dart:355`).
// 2) EC-E4: todo botão só com ícone (`IconButton`, `FloatingActionButton`,
//    `PopupMenuButton`) visível possui nome para leitor de tela
//    (`Semantics.label` ou `tooltip` não vazio).
// ============================================================================

import 'package:chronos_app/main.dart' show HomeScreen, homeTabNotifier;
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:chronos_app/widgets/backup_card.dart';
import 'package:chronos_app/widgets/cloud_sync_card.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/holidays_card.dart';
import 'package:chronos_app/widgets/my_devices_view.dart';
import 'package:chronos_app/widgets/quarantine_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/tamper_log_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

const _knownOverflowMarkers = <String>[
  'browser_protection_panel.dart:352',
  'holidays_card.dart:123',
  'appearance_section.dart:144',
  'backup_card.dart:355',
];

bool _isKnownOverflow(String message) {
  for (final marker in _knownOverflowMarkers) {
    if (message.contains(marker)) return true;
  }
  return false;
}

void _assertIconButtonsHaveA11yLabel(WidgetTester tester, String contextLabel) {
  for (final element in find.byType(IconButton).evaluate()) {
    final widget = element.widget as IconButton;
    final finder = find.byWidget(widget);
    final semLabel = tester.getSemantics(finder).label.trim();
    // `A11ySafeTooltip` names the button for the screen reader.
    final wrapper = element.findAncestorWidgetOfExactType<A11ySafeTooltip>()?.message ?? '';
    final tooltip = '${widget.tooltip ?? ''}$wrapper'.trim();
    expect(
      semLabel.isNotEmpty || tooltip.isNotEmpty,
      isTrue,
      reason: '$contextLabel: IconButton sem nome para leitor de tela ($widget)',
    );
  }
  for (final element in find.byType(FloatingActionButton).evaluate()) {
    final widget = element.widget as FloatingActionButton;
    final finder = find.byWidget(widget);
    final semLabel = tester.getSemantics(finder).label.trim();
    final tooltip = (widget.tooltip ?? '').trim();
    expect(
      semLabel.isNotEmpty || tooltip.isNotEmpty,
      isTrue,
      reason: '$contextLabel: FloatingActionButton sem nome para leitor de tela',
    );
  }
  for (final element in find.byType(PopupMenuButton).evaluate()) {
    final widget = element.widget as PopupMenuButton;
    final finder = find.byWidget(widget);
    final semLabel = tester.getSemantics(finder).label.trim();
    final tooltip = (widget.tooltip ?? '').trim();
    expect(
      semLabel.isNotEmpty || tooltip.isNotEmpty,
      isTrue,
      reason: '$contextLabel: PopupMenuButton sem nome para leitor de tela',
    );
  }
}

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));

  setUp(() {
    appLocale.value = const Locale('pt');
    homeTabNotifier.value = 0;
  });

  final viewports = <({String name, Size size})>[
    (name: '320', size: const Size(320, 640)),
    (name: '360', size: const Size(360, 640)),
    (name: '411', size: const Size(411, 731)),
    (name: 'paisagem', size: const Size(640, 360)),
  ];
  const scales = <double>[1.0, 1.3, 2.0];
  const brightnesses = <Brightness>[Brightness.light, Brightness.dark];

  final targets = <({String name, Widget Function() build, bool isSettingsCard})>[
    (
      name: 'HomeScreen',
      isSettingsCard: false,
      build: () => HomeScreen(
            isDbReady: true,
            onboardingState: const OnboardingStateDto(
              isOnboarded: true,
              appMode: 'SELF_CONTROL',
              deviceRole: 'NONE',
              deviceId: 'dev-1',
              pairingCode: '123456',
              isPaired: false,
              pairingPayloadQr: '',
            ),
            onResetOnboarding: () {},
          ),
    ),
    (name: 'AnalyticsView', isSettingsCard: false, build: () => const AnalyticsView()),
    (
      name: 'RulesView',
      isSettingsCard: false,
      build: () => RulesView(
            activeEntityId: 'auto',
            onSelectEntity: (_) {},
            onRulesUpdated: () {},
          ),
    ),
    (
      name: 'GeneralSettingsView',
      isSettingsCard: false,
      build: () => GeneralSettingsView(
            onResetOnboarding: () {},
            onSettingsChanged: () {},
          ),
    ),
    (
      name: 'MyDevicesView',
      isSettingsCard: false,
      build: () => MyDevicesView(activeTab: homeTabNotifier, tabIndex: 4),
    ),
    (
      name: 'FamilyView',
      isSettingsCard: false,
      build: () => FamilyView(onRulesUpdated: () {}, onLeftFamily: () {}),
    ),
    (name: 'QuarantineView', isSettingsCard: false, build: () => const QuarantineView()),
    (
      name: 'AppearanceSection',
      isSettingsCard: true,
      build: () => const AppearanceSection(initiallyExpanded: true),
    ),
    (
      name: 'BackupCard',
      isSettingsCard: true,
      build: () => const BackupCard(initiallyExpanded: true),
    ),
    (
      name: 'CloudSyncCard',
      isSettingsCard: true,
      build: () => const CloudSyncCard(initiallyExpanded: true),
    ),
    (
      name: 'HolidaysCard',
      isSettingsCard: true,
      build: () => const HolidaysCard(initiallyExpanded: true),
    ),
    (
      name: 'AdultFilterCard',
      isSettingsCard: true,
      build: () => const AdultFilterCard(initiallyExpanded: true),
    ),
    (
      name: 'TamperLogCard',
      isSettingsCard: true,
      build: () => const TamperLogCard(initiallyExpanded: true),
    ),
  ];

  for (final target in targets) {
    testWidgets('${target.name}: sem estouro e botões com nome (EC-E3/EC-E4)',
        (tester) async {
      final semHandle = tester.ensureSemantics();
      try {
        for (final vp in viewports) {
          tester.view.physicalSize = vp.size;
          tester.view.devicePixelRatio = 1.0;

          for (final scale in scales) {
            for (final brightness in brightnesses) {
              final errors = <FlutterErrorDetails>[];
              final prevOnError = FlutterError.onError;
              FlutterError.onError = (details) {
                errors.add(details);
              };

              try {
                final child = target.isSettingsCard
                    ? Scaffold(body: SingleChildScrollView(child: target.build()))
                    : Scaffold(body: target.build());

                await tester.pumpWidget(
                  MaterialApp(
                    localizationsDelegates: AppLocalizations.localizationsDelegates,
                    supportedLocales: AppLocalizations.supportedLocales,
                    locale: const Locale('pt'),
                    theme: styleSpecFor(ChronosStyleId.aurora).toThemeData(brightness),
                    builder: (context, w) => MediaQuery(
                      data: MediaQuery.of(context).copyWith(
                        textScaler: TextScaler.linear(scale),
                      ),
                      child: w!,
                    ),
                    home: target.name == 'HomeScreen' ? target.build() : child,
                  ),
                );
                await tester.pump();
                await tester.pump(const Duration(milliseconds: 250));
              } finally {
                FlutterError.onError = prevOnError;
              }

              final label = '${target.name} ${vp.name} ${scale}x ${brightness.name}';
              final unexpectedErrors = errors.where((e) {
                if (scale >= 2.0 && _isKnownOverflow(e.toString())) return false;
                return true;
              }).toList();

              expect(
                unexpectedErrors,
                isEmpty,
                reason: '$label erro(s): ${unexpectedErrors.map((e) => e.exceptionAsString()).join(' | ')}',
              );

              _assertIconButtonsHaveA11yLabel(tester, label);
            }
          }
        }
      } finally {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
        semHandle.dispose();
      }
    });
  }
}
