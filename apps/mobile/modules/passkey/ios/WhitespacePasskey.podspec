Pod::Spec.new do |s|
  s.name = 'WhitespacePasskey'
  s.version = '0.0.0'
  s.summary = 'Passkeys, and the secret that each one gives.'
  s.license = 'AGPL-3.0-only'
  s.author = 'Whitespace'
  s.homepage = 'https://github.com/wolvesdotink/whitespace'
  s.source = { :path => '.' }
  s.platforms = { :ios => '16.4' }
  s.swift_version = '5.9'
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '*.swift'
end
