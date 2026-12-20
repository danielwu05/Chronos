import 'package:chronos_app/l10n/app_localizations_en.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/chronos_icons.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/rule_icons.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/screen_block_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late FakeRustLibApi fakeApi;

  setUpAll(() {
    fakeApi = FakeRustLibApi();
    RustLib.initMock(api: fakeApi);
  });

  group('Rule icon unit helper', () {
    test('resolveRuleIcon returns custom icon when recognized', () {
      expect(getRuleIconData('sports_esports'), getRuleIconData('gameController'));
      expect(getRuleIconData('movie'), getRuleIconData('filmStrip'));
      expect(getRuleIconData('school'), getRuleIconData('graduationCap'));
      expect(getRuleIconData('work'), getRuleIconData('briefcase'));
      expect(getRuleIconData('unknown_icon_123'), isNull);
      expect(getRuleIconData(null), isNull);

      expect(resolveRuleIcon('sports_esports'), getRuleIconData('gameController'));
      expect(resolveRuleIcon('movie'), getRuleIconData('filmStrip'));
      expect(resolveRuleIcon(null, targetType: 'APP'), PhosphorIcons.gameController);
      expect(resolveRuleIcon(null, targetType: 'SITE'), PhosphorIcons.globe);
      expect(resolveRuleIcon('sports_esports', isBlocked: true), PhosphorIcons.prohibit);
    });
  });

  group('AddBlockDialog icon picker', () {
    testWidgets('allows choosing an icon and passes it in BlockConfigResult', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final prevOnError = FlutterError.onError;
      FlutterError.onError = (details) {
        if (details.exceptionAsString().contains('ListTile background color')) return;
        prevOnError?.call(details);
      };
      addTearDown(() => FlutterError.onError = prevOnError);

      BlockConfigResult? result;

      await tester.pumpWidget(
        _wrapWithApp(
          Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                onPressed: () async {
                  result = await AddBlockDialog.show(
                    context,
                    installedAppsLoader: () async => [
                      const InstalledAppDto(
                        id: 'discord',
                        name: 'Discord',
                        exec: 'discord',
                        iconName: '',
                        iconPath: '',
                      ),
                    ],
                  );
                },
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Open the dialog
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      // Verify the choose icon button is present
      final chooseIconBtn = find.byKey(const ValueKey('choose_rule_icon_button'));
      expect(chooseIconBtn, findsOneWidget);

      // Tap to open the icon picker dialog
      await tester.tap(chooseIconBtn);
      await tester.pumpAndSettle();

      // Pick filmStrip icon
      final movieChoice = find.byKey(const ValueKey('icon_choice_filmStrip'));
      expect(movieChoice, findsOneWidget);
      await tester.tap(movieChoice);
      await tester.pumpAndSettle();

      // Select an app from the list
      await tester.tap(find.text('Discord'));
      await tester.pumpAndSettle();

      // Advance to step 1
      await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
      await tester.pumpAndSettle();

      // Finish / Save rule
      await tester.tap(find.text('Salvar Grupo de Foco'));
      await tester.pumpAndSettle();

      expect(result, isNotNull);
      expect(result!.icon, 'filmStrip');
    });
  });

  group('RulesView display icon', () {
    testWidgets('shows custom icon for rules with icon set and fallback for others', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      fakeApi.rules = const [
        RuleItemDto(
          entityId: 'cinema_rule',
          displayName: 'Cinema & Séries',
          dailyQuotaSeconds: 3600,
          isBlockedCompletely: false,
          mode: 'SELF_CONTROL',
          updatedAtUtc: 1700000000,
          targetType: 'GROUP',
          pattern: '{"apps":[],"sites":["netflix.com"]}',
          icon: 'filmStrip',
          breathSeconds: 0,
        ),
        RuleItemDto(
          entityId: 'estudos_rule',
          displayName: 'Estudos',
          dailyQuotaSeconds: 7200,
          isBlockedCompletely: false,
          mode: 'SELF_CONTROL',
          updatedAtUtc: 1700000000,
          targetType: 'GROUP',
          pattern: '{"apps":[],"sites":[]}',
          icon: 'graduationCap',
          breathSeconds: 0,
        ),
        RuleItemDto(
          entityId: 'default_rule',
          displayName: 'Sem Ícone Customizado',
          dailyQuotaSeconds: 1800,
          isBlockedCompletely: false,
          mode: 'SELF_CONTROL',
          updatedAtUtc: 1700000000,
          targetType: 'SITE',
          pattern: 'example.com',
          icon: null,
          breathSeconds: 0,
        ),
      ];

      await tester.pumpWidget(
        _wrapWithApp(
          Scaffold(
            body: RulesView(
              activeEntityId: '',
              onSelectEntity: (_) {},
              onRulesUpdated: () {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Cinema & Séries'), findsOneWidget);
      expect(find.text('Estudos'), findsOneWidget);
      expect(find.text('Sem Ícone Customizado'), findsOneWidget);

      // Verify custom icons are displayed using PhosphorIcon
      final phosphorIcons = tester.widgetList<PhosphorIcon>(find.byType(PhosphorIcon));
      expect(phosphorIcons.any((pi) => pi.icon == getRuleIconData('filmStrip', PhosphorIconsStyle.light)), isTrue);
      expect(phosphorIcons.any((pi) => pi.icon == getRuleIconData('graduationCap', PhosphorIconsStyle.light)), isTrue);
      expect(phosphorIcons.any((pi) => pi.icon == styledPhosphorIcon(PhosphorIcons.globe, PhosphorIconsStyle.light)), isTrue);
    });
  });

  group('ScreenBlockGuard custom rule icon', () {
    testWidgets('shows custom rule icon when app alert matches rule with icon', (tester) async {
      fakeApi.rules = const [
        RuleItemDto(
          entityId: 'game_group',
          displayName: 'Jogos',
          dailyQuotaSeconds: 0,
          isBlockedCompletely: true,
          mode: 'SELF_CONTROL',
          updatedAtUtc: 1700000000,
          targetType: 'APP',
          pattern: '{"apps":[{"name":"Steam","exec":"steam"}],"sites":[]}',
          icon: 'videogame_asset',
          reason: 'Foco nos estudos',
          breathSeconds: 0,
        ),
      ];

      ScreenAlertDto current = ScreenAlertDto(
        seq: 0,
        atMs: 0,
        kind: '',
        name: '',
        reason: '',
        address: '',
        entityId: '',
        breathSeconds: 0,
      );

      await tester.pumpWidget(
        _wrapWithApp(
          ScreenBlockGuard(
            readAlert: () => current,
            onCoverScreen: () async {},
            onDismissScreen: () async {},
            isWindowVisible: () async => true,
            closeWindow: (_) async {},
            child: const Scaffold(body: Text('home')),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Trigger blocked app alert for steam
      current = ScreenAlertDto(
        seq: 1,
        atMs: DateTime.now().millisecondsSinceEpoch,
        kind: 'app',
        name: 'steam',
        reason: 'quota',
        address: '',
        entityId: 'game_group',
        breathSeconds: 0,
      );

      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();

      // Verify custom icon videogame_asset (mapped to gameController) is displayed in PhosphorIcon
      final phosphorFinder = find.byType(PhosphorIcon);
      expect(phosphorFinder, findsWidgets);
      final icons = tester.widgetList<PhosphorIcon>(phosphorFinder);
      expect(icons.any((pi) => pi.icon == getRuleIconData('gameController', PhosphorIconsStyle.light)), isTrue);
    });
  });

  group('Rule icon l10n', () {
    testWidgets('uses AppLocalizations for Default and icon labels instead of literals', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final prevOnError = FlutterError.onError;
      FlutterError.onError = (details) {
        if (details.exceptionAsString().contains('ListTile background color')) return;
        prevOnError?.call(details);
      };
      addTearDown(() => FlutterError.onError = prevOnError);

      await tester.pumpWidget(
        MaterialApp(
          locale: const Locale('en'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: const [
            _FakeEnLocalizationsDelegate(),
            ...AppLocalizations.localizationsDelegates,
          ],
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                onPressed: () {
                  AddBlockDialog.show(
                    context,
                    installedAppsLoader: () async => const [],
                  );
                },
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      // Default icon label comes from AppLocalizations.padrao, not literal 'Padrão'
      expect(find.text('Default (l10n)'), findsOneWidget);
      expect(find.text('Padrão'), findsNothing);

      // Open icon picker and choose filmStrip -> label comes from AppLocalizations.iconeCinemaFilmes
      await tester.tap(find.byKey(const ValueKey('choose_rule_icon_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('icon_choice_filmStrip')));
      await tester.pumpAndSettle();

      expect(find.text('Cinema / Movies (l10n)'), findsOneWidget);
      expect(find.text('Cinema / Filmes'), findsNothing);
    });
  });
}

class _FakeEnLocalizations extends AppLocalizationsEn {
  _FakeEnLocalizations() : super('en');

  @override
  String get padrao => 'Default (l10n)';

  @override
  String get iconeCinemaFilmes => 'Cinema / Movies (l10n)';
}

class _FakeEnLocalizationsDelegate extends LocalizationsDelegate<AppLocalizations> {
  const _FakeEnLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => locale.languageCode == 'en';

  @override
  Future<AppLocalizations> load(Locale locale) async => _FakeEnLocalizations();

  @override
  bool shouldReload(covariant LocalizationsDelegate<AppLocalizations> old) => false;
}
