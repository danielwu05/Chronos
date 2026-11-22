import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/backup.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/history.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/holidays.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/tamper.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

/// Mock [RustLibApi] implementation for widget tests via `RustLib.initMock`.
///
/// Overrides the endpoints needed by the Phase 1/2 screens with realistic
/// sample data (1 active session, 3 rules, 2 whitelist groups, focus filters,
/// theme `"dark"`, style `""`), and delegates everything else to [noSuchMethod]
/// throwing [UnimplementedError].
class FakeRustLibApi implements RustLibApi {
  String _themeMode = 'dark';
  String _uiStyle = '';
  String _primaryLanguage = 'pt-BR';
  List<RuleItemDto>? rules;
  List<WhitelistGroupDto>? whitelistGroups;
  StreakDto? streak;
  GrayscaleConfigDto grayscaleConfig = const GrayscaleConfigDto(
    mode: 'off',
    scope: 'browser',
    scheduleHour: 22,
    scheduleMinute: 0,
    transitionMinutes: 60,
    endHour: 6,
    endMinute: 0,
    systemSupported: true,
    currentIntensity: 0.0,
  );

  FakeRustLibApi({this.rules, this.whitelistGroups, this.streak});

  @override
  Future<GrayscaleConfigDto> crateApiGrayscaleGetGrayscaleConfig() async => grayscaleConfig;

  @override
  Future<ActionFeedback> crateApiGrayscaleSetGrayscaleConfig({
    required GrayscaleConfigDto config,
  }) async {
    grayscaleConfig = config;
    return const ActionFeedback(success: true, message: 'Configuração de tons de cinza salva.');
  }

  @override
  Future<StreakDto> crateApiHistoryGetStreak() async =>
      streak ?? const StreakDto(current: 3, best: 7);

  @override
  Future<ActionFeedback> crateApiHistoryExportHistoryCsv({
    required int days,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<void> crateApiSimpleInitApp() async {}

  /// A running FOCUS phase, so screens render the "timer running" state (the denser one).
  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async => PomodoroStateDto(
        phase: 'FOCUS',
        cycle: 2,
        totalCycles: 4,
        remainingSeconds: PlatformInt64Util.from(1234),
        focusMinutes: 25,
        breakMinutes: 5,
      );

  @override
  Future<List<BackupFileDto>> crateApiBackupListBackupFiles() async => [
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261120-1200.json',
          fileName: 'chronos-backup-20261120-1200.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(4096),
        ),
      ];

  @override
  void crateApiSimpleSetChronosProfile({required bool dev}) {}

  @override
  Future<String> crateApiSimpleGetThemeMode() async => _themeMode;

  @override
  Future<ActionFeedback> crateApiSimpleSetThemeMode({
    required String mode,
  }) async {
    _themeMode = mode;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<String> crateApiSimpleGetUiStyle() async => _uiStyle;

  @override
  Future<ActionFeedback> crateApiSimpleSetUiStyle({
    required String style,
  }) async {
    _uiStyle = style;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<String> crateApiSimpleGetPrimaryLanguage() async => _primaryLanguage;

  @override
  Future<ActionFeedback> crateApiSimpleSetPrimaryLanguage({
    required String lang,
  }) async {
    _primaryLanguage = lang;
    return ActionFeedback(success: true, message: lang);
  }

  @override
  Future<EngineStatus> crateApiSimpleGetEngineStatus() async {
    return const EngineStatus(
      platform: 'linux',
      isDaemonRunning: true,
      currentTimestampUtc: 1700000000,
    );
  }

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async {
    return const OnboardingStateDto(
      isOnboarded: true,
      appMode: 'strict',
      deviceRole: 'standalone',
      deviceId: 'fake-device-1',
      pairingCode: '123456',
      isPaired: false,
      pairingPayloadQr: '',
    );
  }

  @override
  Stream<LiveEngineTick> crateApiSimpleStartTrackingStream({
    required String entityId,
  }) {
    return Stream.value(
      const LiveEngineTick(
        entityId: 'youtube.com',
        displayName: 'YouTube',
        remainingSeconds: 1200,
        dailyQuotaSeconds: 1800,
        consumedSeconds: 600,
        isActiveNow: true,
        isBackgroundPlayback: false,
        isBlocked: false,
        detectedActivityLabel: 'youtube.com',
        ratchetLockedUntilUtc: null,
        emergencyTokensRemaining: 2,
        leisureLockedUntilUtc: 0,
        targetType: 'site',
        isWeekend: false,
        weekendQuotaSeconds: null,
        activeSessionsJson:
            '[{"entity_id":"youtube.com","display_name":"YouTube","remaining_seconds":1200}]',
      ),
    );
  }

  @override
  TimeLeftDto? crateApiSimpleGetTimeLeftNow() {
    return const TimeLeftDto(
      name: 'YouTube',
      remainingSeconds: 1200,
      label: '20',
      urgency: 0,
    );
  }

  @override
  Future<List<RuleItemDto>> crateApiSimpleGetAllRules() async {
    if (rules != null) return rules!;
    return const [
      RuleItemDto(
        entityId: 'youtube.com',
        displayName: 'YouTube',
        dailyQuotaSeconds: 1800,
        isBlockedCompletely: false,
        mode: 'quota',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1700000000,
        targetType: 'site',
        pattern: 'youtube.com',
        weekendQuotaSeconds: 3600,
        scheduleJson: null,
      ),
      RuleItemDto(
        entityId: 'reddit.com',
        displayName: 'Reddit',
        dailyQuotaSeconds: 900,
        isBlockedCompletely: false,
        mode: 'quota',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1700000000,
        targetType: 'site',
        pattern: 'reddit.com',
        weekendQuotaSeconds: null,
        scheduleJson: null,
      ),
      RuleItemDto(
        entityId: 'steam',
        displayName: 'Steam',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'block',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1700000000,
        targetType: 'app',
        pattern: 'steam',
        weekendQuotaSeconds: null,
        scheduleJson: null,
      ),
    ];
  }

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async {
    return const [
      SiteStatusDto(
        entityId: 'youtube.com',
        displayName: 'YouTube',
        targetType: 'site',
        pattern: 'youtube.com',
        dailyQuotaSeconds: 1800,
        consumedSeconds: 600,
        remainingSeconds: 1200,
        isBlocked: false,
        emergencyTokensRemaining: 2,
        isWeekend: false,
        weekendQuotaSeconds: 3600,
      ),
      SiteStatusDto(
        entityId: 'reddit.com',
        displayName: 'Reddit',
        targetType: 'site',
        pattern: 'reddit.com',
        dailyQuotaSeconds: 900,
        consumedSeconds: 300,
        remainingSeconds: 600,
        isBlocked: false,
        emergencyTokensRemaining: 2,
        isWeekend: false,
        weekendQuotaSeconds: null,
      ),
    ];
  }

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async {
    if (whitelistGroups != null) return List.of(whitelistGroups!);
    return [
      const WhitelistGroupDto(
        groupId: 'study',
        displayName: 'Estudos',
        items: 'arxiv.org\ndocs.python.org',
        createdAtUtc: 1700000000,
      ),
      const WhitelistGroupDto(
        groupId: 'work',
        displayName: 'Trabalho',
        items: 'github.com\nlinear.app',
        createdAtUtc: 1700000000,
      ),
    ];
  }

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async {
    return const FocusFiltersDto(
      blockShorts: true,
      grayscaleMode: false,
      educationalOnly: false,
      blockFeed: true,
      blockComments: false,
      blockNotifications: true,
      ytBlockShorts: true,
      ytBlockPlayables: true,
      ytEducationalMode: false,
      ytBlockSidebar: false,
      ytBlockComments: false,
      ytShowOnlyEnabled: false,
      ytShowOnlyTypes: [],
      igBlockReels: true,
      igBlockFeed: false,
      igBlockComments: false,
      ttBlockFeed: true,
      rdBlockFeed: false,
      rdBlockComments: false,
      rdBlockNsfw: true,
      twBlockFeed: false,
      twBlockTrends: true,
      twBlockSensitive: true,
      liBlockFeed: false,
      globalGrayscale: false,
      globalBlockNotifications: false,
      hudAlpha: 0.85,
      hudHideToEye: false,
      hudScale: 1.0,
      launcherFilterEnabled: false,
      launcherBlockedTags: ['Idle', 'Gacha'],
      launcherBlockedNames: [],
    );
  }

  @override
  Future<AnalyticsSummaryDto> crateApiSimpleGetAnalyticsSummary() async {
    return const AnalyticsSummaryDto(
      totalConsumedTodaySeconds: 1800,
      totalConsumed7DSeconds: 12600,
      dailyAverage7DSeconds: 1800,
      peakDayLabel: 'Qua',
      peakDaySeconds: 3600,
      comparisonVsPrevWeekPercent: -12.5,
      topEntities7D: [
        TopEntityDto(
          entityId: 'youtube.com',
          displayName: 'YouTube',
          targetType: 'site',
          consumedSeconds: 7200,
          percentage: 57.1,
        ),
        TopEntityDto(
          entityId: 'reddit.com',
          displayName: 'Reddit',
          targetType: 'site',
          consumedSeconds: 3600,
          percentage: 28.6,
        ),
      ],
      dailyBreakdown7D: [
        DailyUsageDto(
          dayLabel: 'Seg',
          dateStr: '2026-11-14',
          consumedSeconds: 1200,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Ter',
          dateStr: '2026-11-15',
          consumedSeconds: 2400,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Qua',
          dateStr: '2026-11-16',
          consumedSeconds: 3600,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Qui',
          dateStr: '2026-11-17',
          consumedSeconds: 1500,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Sex',
          dateStr: '2026-11-18',
          consumedSeconds: 1100,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Sáb',
          dateStr: '2026-11-19',
          consumedSeconds: 1000,
          isToday: false,
        ),
        DailyUsageDto(
          dayLabel: 'Dom',
          dateStr: '2026-11-20',
          consumedSeconds: 1800,
          isToday: true,
        ),
      ],
    );
  }

  @override
  Future<List<YtExemptTotalDto>> crateApiYoutubeGetYoutubeExemptTotals({
    required PlatformInt64 days,
  }) async {
    return [
      YtExemptTotalDto(
        typeId: 'educational',
        label: 'Educativo',
        seconds: 1200,
      ),
    ];
  }

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async {
    return const AntiCheatStateDto(
      isActive: false,
      mode: 'NONE',
      nukeRemainingSeconds: 0,
      challengeText: '',
    );
  }

  @override
  List<ConflictDto> crateApiSimpleGetConflicts() => const [];

  @override
  List<HolidayQuotaDto> crateApiHolidaysGetHolidayQuotas() => const [];

  @override
  Future<ActionFeedback> crateApiHolidaysSetHolidayQuota({
    required String entityId,
    PlatformInt64? seconds,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  List<YtContentTypeDto> crateApiYoutubeGetYoutubeContentTypes() => const [
    YtContentTypeDto(id: 'educational', label: 'Educativo'),
    YtContentTypeDto(id: 'podcasts', label: 'Podcasts'),
  ];

  @override
  List<YtCustomRuleDto> crateApiYoutubeGetYoutubeCustomRules() => const [];

  @override
  Future<ActionFeedback> crateApiYoutubeSaveYoutubeCustomRules({
    required List<YtCustomRuleDto> rules,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<List<InstalledAppDto>> crateApiSimpleGetInstalledApplications() async {
    return const [
      InstalledAppDto(
        id: 'firefox',
        name: 'Firefox',
        exec: 'firefox',
        iconName: 'Navegadores',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'code',
        name: 'VS Code',
        exec: 'code',
        iconName: 'Desenvolvimento',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'steam',
        name: 'Steam',
        exec: 'steam',
        iconName: 'Jogos',
        iconPath: '',
      ),
    ];
  }

  @override
  Future<ActionFeedback> crateApiSimpleToggleEntityBlock({
    required String entityId,
    required bool blocked,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<ActionFeedback> crateApiSimpleDeleteRule({
    required String entityId,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<ActionFeedback> crateApiSimpleSetRuleReason({
    required String entityId,
    required String reason,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<ActionFeedback> crateApiSimpleSaveRule({
    required String entityId,
    required String displayName,
    required PlatformInt64 dailyQuotaSeconds,
    required String mode,
    required String targetType,
    required String pattern,
    PlatformInt64? weekendQuotaSeconds,
    String? scheduleJson,
  }) async =>
      const ActionFeedback(success: true, message: 'ok');

  @override
  Future<ActionFeedback> crateApiSimpleSaveWhitelistGroup({
    required String groupId,
    required String displayName,
    required String items,
  }) async {
    final list = whitelistGroups != null ? List<WhitelistGroupDto>.of(whitelistGroups!) : (await crateApiSimpleGetAllWhitelistGroups());
    final idx = list.indexWhere((g) => g.groupId == groupId);
    final group = WhitelistGroupDto(
      groupId: groupId,
      displayName: displayName,
      items: items,
      createdAtUtc: 1700000000,
    );
    if (idx != -1) {
      list[idx] = group;
    } else {
      list.add(group);
    }
    whitelistGroups = list;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<ActionFeedback> crateApiSimpleDeleteWhitelistGroup({
    required String groupId,
  }) async {
    final list = whitelistGroups != null ? List<WhitelistGroupDto>.of(whitelistGroups!) : (await crateApiSimpleGetAllWhitelistGroups());
    list.removeWhere((g) => g.groupId == groupId);
    whitelistGroups = list;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  ExtensionUpdateStatusDto crateApiYoutubeGetExtensionUpdateStatus() =>
      const ExtensionUpdateStatusDto(
        autoUpdate: true,
        latestVersion: '1.1.142',
        firefoxLatestVersion: '1.1.142',
      );

  @override
  int crateApiUpdaterCompareVersions({required String a, required String b}) =>
      a.compareTo(b);

  @override
  List<ExtensionReportDto> crateApiSimpleGetExtensionReports() => const [];

  @override
  bool crateApiSimpleGetDesktopPillEnabled() => true;

  @override
  bool crateApiSimpleGetDesktopPillAutohide() => false;

  @override
  Future<List<SteamTagSuggestionDto>>
  crateApiSimpleGetPopularSteamTagsLocalized({String? lang}) async => const [];

  @override
  Future<List<TagDisplayEntryDto>> crateApiSimpleGetTagDisplayMap({
    required List<String> tags,
    String? lang,
  }) async =>
      const [];

  @override
  String? crateApiHolidaysGetTodayHoliday() => null;

  @override
  List<HolidayDto> crateApiHolidaysGetUpcomingHolidays({required int limit}) =>
      const [HolidayDto(date: '2026-12-25', name: 'Natal')];

  @override
  List<HolidayDto> crateApiHolidaysGetCustomHolidays() => const [];

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: true,
        logAttempts: false,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'cleanbrowsing',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  bool crateApiAdultGetPrivateBrowsingBlock() => true;

  @override
  bool crateApiAdultGetGuestModeBlock() => true;

  @override
  Future<bool> crateApiAdultNetworkDnsFiltersAdult() async => false;

  @override
  IncognitoAccessDto crateApiAdultGetIncognitoAccess() =>
      const IncognitoAccessDto(
        browsers: 1,
        denied: 0,
        deniedBrowsers: [],
        reportedBrowsers: ['chrome'],
      );

  @override
  List<DnsProviderDto> crateApiAdultGetDnsProviders() =>
      const [DnsProviderDto(id: 'cleanbrowsing', label: 'CleanBrowsing Family')];

  @override
  List<AdultAttemptDto> crateApiAdultGetAdultAttempts({required int limit}) =>
      const [];

  @override
  bool crateApiAdultScreenAiSupported() => false;

  @override
  String crateApiTamperGetTamperReaction() => 'restore';

  @override
  VaultStatusDto crateApiTamperGetVaultStatus() => const VaultStatusDto(
        installed: false,
        clockOffsetSeconds: 0,
        penaltyUntilUtc: 0,
      );

  @override
  List<TamperEventDto> crateApiTamperGetTamperEvents({required int limit}) =>
      const [];

  @override
  Future<ActionFeedback> crateApiSimpleSetRuleIcon({
    required String entityId,
    String? icon,
  }) async {
    if (rules != null) {
      final idx = rules!.indexWhere((r) => r.entityId == entityId);
      if (idx != -1) {
        final existing = rules![idx];
        rules![idx] = RuleItemDto(
          entityId: existing.entityId,
          displayName: existing.displayName,
          dailyQuotaSeconds: existing.dailyQuotaSeconds,
          mode: existing.mode,
          targetType: existing.targetType,
          pattern: existing.pattern,
          isBlockedCompletely: existing.isBlockedCompletely,
          weekendQuotaSeconds: existing.weekendQuotaSeconds,
          scheduleJson: existing.scheduleJson,
          ratchetLockedUntilUtc: existing.ratchetLockedUntilUtc,
          reason: existing.reason,
          icon: icon,
          updatedAtUtc: existing.updatedAtUtc,
        );
      }
    }
    return const ActionFeedback(success: true, message: '');
  }

  @override
  dynamic noSuchMethod(Invocation invocation) {
    throw UnimplementedError(invocation.memberName.toString());
  }
}
