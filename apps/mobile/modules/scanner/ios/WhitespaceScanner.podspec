Pod::Spec.new do |s|
  s.name = 'WhitespaceScanner'
  s.version = '0.0.0'
  s.summary = 'Shows what the camera sees, and hands out one picture of it at a time.'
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
