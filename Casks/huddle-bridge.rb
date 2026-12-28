cask "huddle-bridge" do
  version "0.4.0"
  sha256 "121617bfbe51a56cb6b6f9fa52a21fc1b63650ea076400f26e85fa2fd86e08be"

  url "https://github.com/jdurvalino/Huddle-Bridge/releases/download/v#{version}/HuddleBridge-#{version}.dmg"
  name "Huddle Bridge"
  desc "Menu bar meeting recorder for Teams, Zoom and Google Meet"
  homepage "https://github.com/jdurvalino/Huddle-Bridge"

  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64

  app "HuddleBridge.app"

  zap trash: "~/Library/Preferences/com.jdurvalino.huddle-bridge.plist"

  caveats <<~EOS
    Huddle Bridge is ad-hoc signed and not notarized. On the first launch,
    open System Settings > Privacy & Security and choose Open Anyway.
    Requires macOS 14.2 or later.
  EOS
end
