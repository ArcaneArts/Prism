require 'json'

package = JSON.parse(File.read(File.join(__dir__, 'package.json')))

# CocoaPods fallback for Capacitor apps that do not use Swift Package Manager. The core sources are
# compiled into the same module, so `import PrismNativeCore` is guarded by `canImport`.
Pod::Spec.new do |s|
  s.name = 'PrismMobileNative'
  s.version = package['version']
  s.summary = package['description']
  s.license = 'Proprietary'
  s.homepage = 'https://github.com/ArcaneArts/Prism'
  s.author = 'Arcane Arts'
  s.source = { :git => 'https://github.com/ArcaneArts/Prism.git', :tag => s.version.to_s }
  s.source_files = 'ios/Sources/PrismNativePlugin/**/*.swift', 'ios/PrismNativeCore/Sources/PrismNativeCore/**/*.swift'
  s.ios.deployment_target = '14.0'
  s.dependency 'Capacitor'
  s.swift_version = '5.9'
end
