Pod::Spec.new do |s|
  s.name = 'WhitespacePush'
  s.version = '0.0.0'
  s.summary = 'The device token of Apple, and what a press on a notification does.'
  s.license = 'AGPL-3.0-only'
  s.author = 'Whitespace'
  s.homepage = 'https://github.com/wolvesdotink/whitespace'
  s.source = { :path => '.' }
  s.platforms = { :ios => '16.4' }
  s.swift_version = '5.9'
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '*.swift'
  # The app's entitlement `aps-environment` names this setting (app.config.js).
  s.user_target_xcconfig = {
    'APS_ENVIRONMENT[config=Debug]' => 'development',
    'APS_ENVIRONMENT[config=Release]' => 'production'
  }
end
