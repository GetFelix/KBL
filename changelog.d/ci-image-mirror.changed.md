The dev stack and the tracker and dashboard images pull their base images
(node, rust, debian and nginx-unprivileged) from Amazon's public mirror,
public.ecr.aws, instead of Docker Hub, which was refusing GitHub's runners.
The dashboard's pinned digests are unchanged, so the images are the same.
