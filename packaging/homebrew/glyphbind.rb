# Homebrew cask for Glyphbind. Use it from a tap (github.com/kishangeo/homebrew-tap,
# Casks/glyphbind.rb): `brew install --cask kishangeo/tap/glyphbind`.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
cask "glyphbind" do
  version "0.8.0"
  sha256 "941d5946dffbb6fc546b24b45105d7b01df8fabf37ccbd964b9b69c66846574f"

  url "https://github.com/kishangeo/glyphbind/releases/download/v#{version}/Glyphbind-macos-universal.dmg"
  name "Glyphbind"
  desc "Offline PDF editor and reader for research documents"
  homepage "https://glyphbind.vercel.app/"

  app "Glyphbind.app"
  binary "#{appdir}/Glyphbind.app/Contents/Resources/bin/glyphbind"

  zap trash: "~/Library/Application Support/Glyphbind"
end
