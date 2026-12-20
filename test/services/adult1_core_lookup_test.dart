import 'package:chronos_app/services/adult_domain_list.dart';
import 'package:flutter_test/flutter_test.dart';

// ADULT-1: o Dart (WebBlockServer no W, guarda/Navegador focado no A) consulta a MESMA lista do núcleo
// (sementes + lista completa, como o proxy do Linux) por um gancho ligado no main depois do RustLib.init.
void main() {
  tearDown(() => AdultDomainList.coreLookup = null);

  test('domínio fora das sementes é bloqueado quando o núcleo o conhece', () {
    AdultDomainList.coreLookup = (h) => h == 'some-adult-site.example';
    expect(AdultDomainList.isAdultDomain('some-adult-site.example'), isTrue);
    expect(AdultDomainList.isAdultDomain('https://some-adult-site.example/x'), isTrue);
  });

  test('subdomínios www./m. chegam ao núcleo normalizados e casam', () {
    final asked = <String>[];
    AdultDomainList.coreLookup = (h) {
      asked.add(h);
      return h.endsWith('some-adult-site.example');
    };
    expect(AdultDomainList.isAdultDomain('m.some-adult-site.example'), isTrue);
    expect(AdultDomainList.isAdultDomain('https://WWW.some-adult-site.example:443/a'), isTrue);
    expect(asked.every((h) => h == h.toLowerCase() && !h.contains('/') && !h.contains(':')), isTrue, reason: '$asked');
  });

  test('sem gancho (antes do RustLib.init) → só sementes, sem erro', () {
    expect(AdultDomainList.isAdultDomain('pornhub.com'), isTrue);
    expect(AdultDomainList.isAdultDomain('some-adult-site.example'), isFalse);
  });

  test('núcleo falha (exceção) → cai nas sementes sem quebrar', () {
    AdultDomainList.coreLookup = (_) => throw StateError('rust not ready');
    expect(AdultDomainList.isAdultDomain('xvideos.com'), isTrue);
    expect(AdultDomainList.isAdultDomain('some-adult-site.example'), isFalse);
  });

  test('host local/vazio nunca consulta o núcleo', () {
    var calls = 0;
    AdultDomainList.coreLookup = (_) {
      calls++;
      return true;
    };
    for (final h in ['', 'localhost', '127.0.0.1', 'http://127.0.0.1:5545/blocked']) {
      expect(AdultDomainList.isAdultDomain(h), isFalse, reason: h);
    }
    expect(calls, 0);
  });

  test('site comum não é bloqueado', () {
    AdultDomainList.coreLookup = (_) => false;
    expect(AdultDomainList.isAdultDomain('en.wikipedia.org'), isFalse);
  });
}
