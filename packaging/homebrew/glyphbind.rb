# Homebrew cask for Glyphbind. Use it from a tap (github.com/kishangeo/homebrew-tap,
# Casks/glyphbind.rb): `brew install --cask kishangeo/tap/glyphbind`.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
cask "glyphbind" do
  version "0.5.0"
  sha256 "ce96b0b51b5269ac695490f72ca8f1aa4b668487eba786b092c2b5653f010ce8"

  url "https://github.com/kishangeo/glyphbind/releases/download/v#{version}/Glyphbind-macos-universal.dmg"
  name "Glyphbind"
  desc "Offline PDF editor and reader for research documents"
  homepage "https://glyphbind.vercel.app/"

  app "Glyphbind.app"
  binary "#{appdir}/Glyphbind.app/Contents/Resources/bin/glyphbind"

  zap trash: "~/Library/Application Support/Glyphbind"
end
