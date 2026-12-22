Pod::Spec.new do |s|
  s.name = 'WhitespaceVault'
  s.version = '0.0.0'
  s.summary = 'The native client core, and the Keychain items it seals its storage under.'
  s.license = 'AGPL-3.0-only'
  s.author = 'Whitespace'
  s.homepage = 'https://github.com/wolvesdotink/whitespace'
  s.source = { :path => '.' }
  s.platforms = { :ios => '16.4' }
  s.swift_version = '5.9'
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '*.swift'
  s.vendored_frameworks = 'ws_native.xcframework'
  unless File.exist?(File.join(__dir__, 'ws_native.xcframework'))
    raise 'ws_native.xcframework is missing: run apps/mobile/scripts/build-native.sh ios'
  end
end
