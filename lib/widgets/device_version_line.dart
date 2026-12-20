// VERSION-COMPAT mini 2: versão do app de um aparelho do grupo + aviso "Atualize este aparelho".
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:flutter/material.dart';

class DeviceVersionLine extends StatelessWidget {
  const DeviceVersionLine({super.key, required this.deviceId, required this.appVersion, required this.needsUpdate});

  final String deviceId;
  final String appVersion;
  final bool needsUpdate;

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Wrap(
      spacing: context.space(2),
      runSpacing: context.space(1),
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(appVersion.isEmpty ? tr.versaoDesconhecida : 'v$appVersion',
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
        if (needsUpdate)
          Container(
            key: Key('device_needs_update_$deviceId'),
            padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: 2),
            decoration: BoxDecoration(
              color: tokens.warning.withValues(alpha: 0.16),
              borderRadius: BorderRadius.circular(tokens.radiusLg * 4),
            ),
            child: Text.rich(
              TextSpan(children: [
                WidgetSpan(
                  alignment: PlaceholderAlignment.middle,
                  child: Padding(
                    padding: EdgeInsets.only(right: context.space(1)),
                    child: Icon(Icons.system_update_alt, size: 14, color: tokens.text),
                  ),
                ),
                TextSpan(text: tr.atualizeEsteAparelho),
              ]),
              style: context.text.labelSmall?.copyWith(color: tokens.text, fontWeight: FontWeight.w600),
            ),
          ),
      ],
    );
  }
}
