import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';

/// Reusable collapsible card section for settings and management views.
///
/// Starts expanded by default (user preference); [initiallyExpanded] = false starts collapsed.
/// The expanded/collapsed state is preserved across rebuilds during the session.
/// When [forceExpanded] is true (e.g. when matching an active search query),
/// the section expands automatically.
/// Respects [MediaQuery.disableAnimations].
class CollapsibleSection extends StatefulWidget {
  final String? id;
  final String title;
  final IconData icon;
  final Color? iconColor;
  final String? summary;
  final Widget? summaryWidget;
  final Widget child;
  final bool initiallyExpanded;
  final bool forceExpanded;
  final ValueChanged<bool>? onExpandedChanged;

  const CollapsibleSection({
    super.key,
    this.id,
    required this.title,
    required this.icon,
    this.iconColor,
    this.summary,
    this.summaryWidget,
    required this.child,
    this.initiallyExpanded = true,
    this.forceExpanded = false,
    this.onExpandedChanged,
  });

  @override
  State<CollapsibleSection> createState() => CollapsibleSectionState();
}

class CollapsibleSectionState extends State<CollapsibleSection> {
  static final Map<String, bool> _sessionStates = {};

  /// Clears the session expanded states (useful between test runs).
  @visibleForTesting
  static void resetSessionState() {
    _sessionStates.clear();
  }

  String get _sectionKey => widget.id ?? widget.title;

  late bool _isExpanded;

  @override
  void initState() {
    super.initState();
    if (widget.forceExpanded) {
      _isExpanded = true;
    } else {
      _isExpanded = _sessionStates[_sectionKey] ?? widget.initiallyExpanded;
    }
  }

  @override
  void didUpdateWidget(covariant CollapsibleSection oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.forceExpanded != oldWidget.forceExpanded) {
      setState(() {
        if (widget.forceExpanded) {
          _isExpanded = true;
        } else {
          _isExpanded = _sessionStates[_sectionKey] ?? widget.initiallyExpanded;
        }
      });
    }
  }

  void _toggle() {
    setState(() {
      _isExpanded = !_isExpanded;
      _sessionStates[_sectionKey] = _isExpanded;
    });
    widget.onExpandedChanged?.call(_isExpanded);
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;

    final summaryContent = widget.summaryWidget ??
        (widget.summary != null && widget.summary!.isNotEmpty
            ? Text(
                widget.summary!,
                style: context.text.bodyMedium?.copyWith(
                  color: tokens.mutedText,
                ),
                overflow: TextOverflow.ellipsis,
                maxLines: 1,
              )
            : null);

    return ChronosCard(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          InkWell(
            onTap: _toggle,
            borderRadius: BorderRadius.circular(tokens.radiusMd),
            child: Padding(
              padding: EdgeInsets.all(context.space(4)),
              child: Row(
                children: [
                  PhosphorIcon(
                    widget.icon,
                    color: widget.iconColor ?? tokens.primary,
                    size: context.space(5),
                  ),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Row(
                      children: [
                        Flexible(
                          child: Text(
                            widget.title,
                            style: context.text.titleMedium?.copyWith(
                              color: tokens.text,
                              fontWeight: FontWeight.bold,
                            ),
                            overflow: TextOverflow.ellipsis,
                            maxLines: 1,
                          ),
                        ),
                        if (summaryContent != null) ...[
                          SizedBox(width: context.space(2)),
                          Expanded(
                            child: summaryContent,
                          ),
                        ],
                      ],
                    ),
                  ),
                  SizedBox(width: context.space(1)),
                  ChronosIcon(
                    _isExpanded ? ChronosGlyph.caretUp : ChronosGlyph.caretDown,
                    color: tokens.mutedText,
                    size: context.space(5),
                  ),
                ],
              ),
            ),
          ),
          AnimatedSize(
            duration: disableAnimations
                ? Duration.zero
                : const Duration(milliseconds: 250),
            curve: Curves.easeInOut,
            alignment: Alignment.topCenter,
            child: _isExpanded
                ? Padding(
                    padding: EdgeInsets.fromLTRB(
                      context.space(4),
                      0,
                      context.space(4),
                      context.space(4),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Divider(
                          color: tokens.border,
                          height: context.space(4),
                        ),
                        widget.child,
                      ],
                    ),
                  )
                : const SizedBox.shrink(),
          ),
        ],
      ),
    );
  }
}
