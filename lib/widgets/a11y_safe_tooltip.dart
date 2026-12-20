import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/semantics.dart';

/// CRASH-A11Y-W2: força a plataforma nos testes (`true` = Windows).
@visibleForTesting
bool? debugA11yIsWindowsOverride;

bool get _isWindows => debugA11yIsWindowsOverride ?? (!kIsWeb && Platform.isWindows);

/// True quando um [Tooltip] pode derrubar o app: o `OverlayPortal` do Tooltip reparenta nós de semântica e a ponte de
/// acessibilidade do motor no Windows cai (`AccessibilityBridge::CreateRemoveReparentedNodesUpdate`, CRASH-A11Y-W/W2).
/// No Windows `accessibleNavigation` nunca fica verdadeiro (provado na VM 18/12, nem com o Narrador), mas a semântica liga com o
/// Narrador ou com qualquer cliente UI Automation → no Windows vale a semântica ligada. Linux/Android: só `accessibleNavigation`.
bool tooltipsUnsafeOf(BuildContext context) {
  if (MediaQuery.maybeAccessibleNavigationOf(context) ?? false) return true;
  if (!_isWindows) return false;
  return _SemanticsOnScope.maybeOf(context) ?? SemanticsBinding.instance.semanticsEnabled;
}

/// Reconstrói quem depende de [tooltipsUnsafeOf] quando a semântica liga/desliga (fica no topo do app).
class A11yTooltipGate extends StatefulWidget {
  final Widget child;
  const A11yTooltipGate({super.key, required this.child});

  @override
  State<A11yTooltipGate> createState() => _A11yTooltipGateState();
}

class _A11yTooltipGateState extends State<A11yTooltipGate> {
  late bool _on = SemanticsBinding.instance.semanticsEnabled;

  void _changed() {
    final on = SemanticsBinding.instance.semanticsEnabled;
    if (on != _on && mounted) setState(() => _on = on);
  }

  @override
  void initState() {
    super.initState();
    SemanticsBinding.instance.addSemanticsEnabledListener(_changed);
  }

  @override
  void dispose() {
    SemanticsBinding.instance.removeSemanticsEnabledListener(_changed);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => _SemanticsOnScope(on: _on, child: widget.child);
}

class _SemanticsOnScope extends InheritedWidget {
  final bool on;
  const _SemanticsOnScope({required this.on, required super.child});

  static bool? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_SemanticsOnScope>()?.on;

  @override
  bool updateShouldNotify(_SemanticsOnScope old) => old.on != on;
}

/// Tooltip that avoids creating a [Tooltip] overlay when it could crash the accessibility bridge ([tooltipsUnsafeOf]),
/// while preserving the accessibility label via [Semantics].
class A11ySafeTooltip extends StatelessWidget {
  final String message;
  final Widget child;

  const A11ySafeTooltip({
    super.key,
    required this.message,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    if (message.isEmpty) return child;
    if (tooltipsUnsafeOf(context)) {
      return Semantics(label: message, child: child);
    }
    return Tooltip(message: message, child: child);
  }
}
