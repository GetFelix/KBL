The quick start pulls the images the tracker and dashboard Dockerfiles build from before it builds them,
and tries again after 15, 30 and 60 seconds when a pull fails, so a registry answering 429 Too Many
Requests for a moment no longer stops the build. Starting from published images skips this.
