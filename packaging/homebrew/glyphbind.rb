# Homebrew cask for Glyphbind. Use it from a tap (github.com/kishangeo/homebrew-tap,
# Casks/glyphbind.rb): `brew install --cask kishangeo/tap/glyphbind`.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
cask "glyphbind" do
  version "0.7.1"
  sha256 "6a148826da8bb8e4ddbf6a00fc326ca533a2fdf3af560e3d3734cf393fe53a40"

  url "https://github.com/kishangeo/glyphbind/releases/download/v#{version}/Glyphbind-macos-universal.dmg"
  name "Glyphbind"
  desc "Offline PDF editor and reader for research documents"
  homepage "https://glyphbind.vercel.app/"

  app "Glyphbind.app"
  binary "#{appdir}/Glyphbind.app/Contents/Resources/bin/glyphbind"

  zap trash: "~/Library/Application Support/Glyphbind"
end
