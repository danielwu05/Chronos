import 'package:flutter/material.dart';

import '../theme/breakpoints.dart';
import '../theme/theme_context.dart';

class ChronosDestination {
  final Widget icon;
  final Widget? selectedIcon;
  final String label;
  final String? shortLabel;
  final String? subtitle;

  const ChronosDestination({
    required this.icon,
    this.selectedIcon,
    required this.label,
    this.shortLabel,
    this.subtitle,
  });
}

class ChronosScaffold extends StatefulWidget {
  final List<ChronosDestination> destinations;
  final int selectedIndex;
  final ValueChanged<int> onSelected;
  final List<Widget> pages;
  final Widget? header;
  final PreferredSizeWidget? appBar;
  final Widget? sidebarHeader;
  final Widget? sidebarFooter;
  final Widget? compactSidebarFooter;

  const ChronosScaffold({
    super.key,
    required this.destinations,
    required this.selectedIndex,
    required this.onSelected,
    required this.pages,
    this.header,
    this.appBar,
    this.sidebarHeader,
    this.sidebarFooter,
    this.compactSidebarFooter,
  });

  @override
  State<ChronosScaffold> createState() => _ChronosScaffoldState();
}

class _ChronosScaffoldState extends State<ChronosScaffold> {
  final GlobalKey _pagesKey = GlobalKey();

  @override
  Widget build(BuildContext context) {
    final breakpoint = ChronosBreakpoint.of(context);

    switch (breakpoint) {
      case ChronosBreakpoint.compact:
        return _buildCompact(context);
      case ChronosBreakpoint.medium:
        return _buildMedium(context);
      case ChronosBreakpoint.expanded:
        return _buildExpanded(context);
    }
  }

  Widget _buildContent(BuildContext context, {required bool isExpanded}) {
    Widget content = KeyedSubtree(
      key: _pagesKey,
      child: IndexedStack(
        index: widget.selectedIndex,
        children: [
          for (final page in widget.pages) RepaintBoundary(child: page),
        ],
      ),
    );

    if (isExpanded) {
      content = Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1200),
          child: content,
        ),
      );
    }

    return content;
  }

  Widget _buildCompact(BuildContext context) {
    final body = widget.header != null && widget.appBar == null
        ? Column(
            children: [
              widget.header!,
              Expanded(child: _buildContent(context, isExpanded: false)),
            ],
          )
        : _buildContent(context, isExpanded: false);

    return Scaffold(
      appBar: widget.appBar,
      body: body,
      bottomNavigationBar: NavigationBar(
        selectedIndex: widget.selectedIndex,
        onDestinationSelected: widget.onSelected,
        destinations: widget.destinations.map((d) {
          return NavigationDestination(
            icon: d.icon,
            selectedIcon: d.selectedIcon ?? d.icon,
            label: d.shortLabel ?? d.label,
          );
        }).toList(),
      ),
    );
  }

  Widget _buildMedium(BuildContext context) {
    final t = context.tokens;
    final railFooter = widget.compactSidebarFooter ?? widget.sidebarFooter;

    return Scaffold(
      body: Row(
        children: [
          NavigationRail(
            backgroundColor: t.sidebarBg,
            selectedIndex: widget.selectedIndex,
            onDestinationSelected: widget.onSelected,
            labelType: NavigationRailLabelType.none,
            trailing: railFooter != null
                ? Padding(
                    padding: EdgeInsets.only(
                      top: context.space(2),
                      bottom: context.space(3),
                    ),
                    child: railFooter,
                  )
                : null,
            destinations: widget.destinations.map((d) {
              return NavigationRailDestination(
                icon: Semantics(label: d.label, button: true, child: d.icon),
                selectedIcon: Semantics(
                  label: d.label,
                  button: true,
                  child: d.selectedIcon ?? d.icon,
                ),
                label: Text(d.label),
              );
            }).toList(),
          ),
          VerticalDivider(width: 1, thickness: 1, color: t.border),
          Expanded(
            child: Column(
              children: [
                ?widget.header,
                Expanded(child: _buildContent(context, isExpanded: false)),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildExpanded(BuildContext context) {
    return Scaffold(
      body: Row(
        children: [
          _buildSidebar(context),
          Expanded(
            child: Column(
              children: [
                ?widget.header,
                Expanded(child: _buildContent(context, isExpanded: true)),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSidebar(BuildContext context) {
    final t = context.tokens;

    return Container(
      width: 240,
      decoration: BoxDecoration(
        color: t.sidebarBg,
        border: Border(
          right: BorderSide(color: t.border, width: t.borderWidth),
        ),
      ),
      child: Column(
        children: [
          if (widget.sidebarHeader != null)
            widget.sidebarHeader!
          else
            _buildDefaultSidebarHeader(context),
          Divider(height: 1, thickness: 1, color: t.border),
          SizedBox(height: context.space(2)),
          Expanded(
            child: ListView.builder(
              itemCount: widget.destinations.length,
              padding: EdgeInsets.symmetric(
                horizontal: context.space(2),
                vertical: context.space(1),
              ),
              itemBuilder: (context, idx) {
                final d = widget.destinations[idx];
                final isSelected = widget.selectedIndex == idx;

                return Padding(
                  padding: EdgeInsets.only(bottom: context.space(1)),
                  child: Material(
                    color: isSelected
                        ? t.primary.withValues(alpha: 0.14)
                        : Colors.transparent,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(t.radiusSm),
                      side: isSelected
                          ? BorderSide(
                              color: t.primary.withValues(alpha: 0.5),
                              width: t.borderWidth,
                            )
                          : BorderSide.none,
                    ),
                    child: InkWell(
                      borderRadius: BorderRadius.circular(t.radiusSm),
                      onTap: () => widget.onSelected(idx),
                      child: Padding(
                        padding: EdgeInsets.symmetric(
                          horizontal: context.space(3),
                          vertical: context.space(2),
                        ),
                        child: Row(
                          children: [
                            IconTheme(
                              data: IconThemeData(
                                color: isSelected ? t.primary : t.mutedText,
                                size: 20,
                              ),
                              child: isSelected
                                  ? (d.selectedIcon ?? d.icon)
                                  : d.icon,
                            ),
                            SizedBox(width: context.space(3)),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Text(
                                    d.label,
                                    style: context.text.bodyMedium?.copyWith(
                                      fontWeight: isSelected
                                          ? FontWeight.bold
                                          : FontWeight.w500,
                                      color: isSelected ? t.text : t.mutedText,
                                    ),
                                  ),
                                  if (d.subtitle != null) ...[
                                    SizedBox(height: context.space(1) / 2),
                                    Text(
                                      d.subtitle!,
                                      style: context.text.labelSmall?.copyWith(
                                        color: t.mutedText.withValues(alpha: 0.8),
                                      ),
                                    ),
                                  ],
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          if (widget.sidebarFooter != null) ...[
            Divider(height: 1, thickness: 1, color: t.border),
            Padding(
              padding: EdgeInsets.all(context.space(3)),
              child: widget.sidebarFooter!,
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildDefaultSidebarHeader(BuildContext context) {
    final t = context.tokens;

    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: context.space(4),
        vertical: context.space(4),
      ),
      child: Row(
        children: [
          Container(
            padding: EdgeInsets.all(context.space(2)),
            decoration: BoxDecoration(
              color: t.primary.withValues(alpha: 0.16),
              borderRadius: BorderRadius.circular(t.radiusSm),
            ),
            child: Icon(Icons.hourglass_bottom, color: t.primary, size: 22),
          ),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Chronos',
                  style: context.text.titleMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    letterSpacing: 0.5,
                    color: t.text,
                  ),
                ),
                Text(
                  'Focus Engine',
                  style: context.text.labelSmall?.copyWith(
                    color: t.primary,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
