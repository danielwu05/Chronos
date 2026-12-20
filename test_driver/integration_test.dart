// ignore_for_file: avoid_print
import 'dart:io';
import 'package:integration_test/integration_test_driver_extended.dart';

Future<void> main() async {
  await integrationDriver(
    onScreenshot: (String screenshotName, List<int> screenshotBytes, [Map<String, Object?>? args]) async {
      final platform = Platform.environment['QA_PLATFORM'] ?? Platform.operatingSystem;
      final dir = Directory('build/qa-shots/$platform');
      if (!dir.existsSync()) {
        dir.createSync(recursive: true);
      }
      final file = File('${dir.path}/$screenshotName.png');
      await file.writeAsBytes(screenshotBytes);
      print('Screenshot gravado: ${file.path} (${screenshotBytes.length} bytes)');
      return true;
    },
  );
}
